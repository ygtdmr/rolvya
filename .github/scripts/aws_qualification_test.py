"""Offline checks of the AWS isolation test: its template, its limits and its clean-up."""
from fnmatch import fnmatchcase
import importlib.util
import json
from pathlib import Path
import unittest

FOLDER = Path(__file__).resolve().parents[2] / 'deploy/aws-qualification'
spec = importlib.util.spec_from_file_location('qualify', FOLDER / 'qualify.py')
qualify = importlib.util.module_from_spec(spec)
spec.loader.exec_module(qualify)
ACCOUNT = '123456789012'
DIGEST = 'sha256:' + 'a' * 64


class Template(unittest.TestCase):
    def setUp(self):
        self.text = (FOLDER / 'template.json').read_text()
        self.resources = json.loads(self.text)['Resources']

    def of(self, kind):
        return {name: r['Properties'] for name, r in self.resources.items() if r['Type'] == kind}

    def test_nothing_gives_a_task_a_way_out(self):
        kinds = {r['Type'] for r in self.resources.values()}
        for kind in ('InternetGateway', 'NatGateway', 'EgressOnlyInternetGateway', 'Route', 'EIP', 'VPCPeeringConnection'):
            self.assertNotIn(f'AWS::EC2::{kind}', kinds)
        group = self.of('AWS::EC2::SecurityGroup')['TaskGroup']
        self.assertNotIn('SecurityGroupIngress', group)
        self.assertEqual([(r['ToPort'], 'CidrIp' in r) for r in group['SecurityGroupEgress']], [(443, False)])
        egress = self.of('AWS::EC2::SecurityGroupEgress')
        self.assertEqual([r['DestinationSecurityGroupId'] for r in egress.values()], [{'Ref': 'EndpointGroup'}])
        rules = self.of('AWS::Route53Resolver::FirewallRuleGroup')['NameRules']['FirewallRules']
        self.assertEqual([r['Action'] for r in sorted(rules, key=lambda r: r['Priority'])], ['ALLOW', 'BLOCK'])

    def test_endpoints_serve_only_this_account_and_image_layers(self):
        endpoints = self.of('AWS::EC2::VPCEndpoint')
        self.assertEqual(sum(e['VpcEndpointType'] == 'Interface' for e in endpoints.values()), qualify.ENDPOINTS)
        for name, endpoint in endpoints.items():
            (rule,) = endpoint['PolicyDocument']['Statement']
            if name == 'StorageEndpoint':
                self.assertEqual(rule['Action'], 's3:GetObject')
                self.assertIn('starport-layer-bucket/*', rule['Resource']['Fn::Sub'])
            else:
                self.assertEqual(rule['Condition'], {'StringEquals': {'aws:PrincipalAccount': {'Ref': 'AWS::AccountId'}}})

    def test_tasks_have_the_shape_that_the_controller_accepts(self):
        tasks = self.of('AWS::ECS::TaskDefinition')
        self.assertEqual(set(tasks), {'CheckA', 'CheckB', 'Hold'})
        for task in tasks.values():
            self.assertEqual((task['Cpu'], task['Memory'], task['NetworkMode']), ('1024', '2048', 'awsvpc'))
            self.assertNotEqual(task['TaskRoleArn'], task['ExecutionRoleArn'])
            (container,) = task['ContainerDefinitions']
            self.assertTrue(container['ReadonlyRootFilesystem'])
            self.assertEqual(container['User'], '10001:10001')
            self.assertEqual(container['LinuxParameters'], {'Capabilities': {'Drop': ['ALL']}})
            for absent in ('EntryPoint', 'Environment', 'Secrets', 'MountPoints', 'PortMappings'):
                self.assertNotIn(absent, container)

    def test_each_secret_has_one_reader_and_an_end(self):
        policies = self.of('AWS::SecretsManager::ResourcePolicy')
        self.assertEqual(len(policies), qualify.SECRETS)
        for policy in policies.values():
            others, expired, reader = policy['ResourcePolicy']['Statement']
            role = reader['Principal']['AWS']
            self.assertEqual((others['Effect'], others['Condition']), ('Deny', {'ArnNotEquals': {'aws:PrincipalArn': role}}))
            self.assertEqual(expired['Effect'], 'Deny')
            self.assertIn('DateGreaterThanEquals', expired['Condition'])

    def test_wide_permissions_are_only_the_unavoidable_ones(self):
        wide = set()
        roles = [p['PolicyDocument'] for r in self.of('AWS::IAM::Role').values() for p in r.get('Policies', [])]
        for document in roles + [p['PolicyDocument'] for p in self.of('AWS::IAM::Policy').values()]:
            for rule in document['Statement']:
                actions = [rule['Action']] if isinstance(rule['Action'], str) else rule['Action']
                self.assertFalse(any('*' in action for action in actions))
                if rule['Effect'] == 'Allow' and rule['Resource'] == '*':
                    wide.update(actions)
        self.assertEqual(wide, {'ecr:GetAuthorizationToken', 'ecs:ListTasks', 'ecs:DescribeTaskDefinition'})

    def test_the_first_step_creates_only_the_image_repository(self):
        self.assertEqual([n for n, r in self.resources.items() if r.get('Condition') != 'Ready'], ['Repository'])
        self.assertLess(len(self.text.encode()), 51200, 'the AWS limit for a template in the request')


class FakeAws:
    """Answers like AWS for one account; remembers what exists."""

    def __init__(self, account=ACCOUNT, arn='assumed-role/admin/me', leak=None, broken=None):
        self.account, self.arn, self.leak, self.broken = account, arn, leak, broken
        self.stack, self.tasks, self.tokens, self.calls, self.operator = False, {}, {}, [], set()

    def __call__(self, *arguments, credentials=None, stdin=None):
        service, action = arguments[:2]
        self.calls.append(action)
        if credentials is None:
            self.operator.add(service + ':' + ''.join(word.capitalize() for word in action.split('-')))
        value = lambda flag: arguments[arguments.index(flag) + 1]
        if action == self.broken:
            raise qualify.Refused('ServerException')
        if action == 'get-caller-identity':
            return {'Account': self.account, 'Arn': f'arn:aws:sts::{self.account}:{self.arn}'}
        if action == 'describe-managed-prefix-lists':
            return {'PrefixLists': [{'PrefixListId': 'pl-1234'}]}
        if action == 'create-stack':
            self.stack = True
        if action == 'delete-stack':
            self.stack = False
        if action == 'describe-stacks':
            if not self.stack:
                raise qualify.Refused('ValidationError', 'Stack does not exist')
            names = ('Registry', 'Cluster', 'Subnet', 'TaskGroup', 'ControllerRole', 'TaskRoleA', 'TaskRoleB', 'CheckA',
                     'CheckB', 'Hold', 'SecretA')
            return {'Stacks': [{'Outputs': [{'OutputKey': n, 'OutputValue': n} for n in names]}]}
        if action == 'assume-role':
            return {'Credentials': {'AccessKeyId': 'k', 'SecretAccessKey': 's', 'SessionToken': 't'}}
        if action == 'simulate-principal-policy':
            names = arguments[arguments.index('--action-names') + 1:]
            return {'EvaluationResults': [{'EvalActionName': n, 'EvalDecision': 'implicitDeny'} for n in names]}
        if action == 'run-task':
            if '--overrides' in arguments:
                raise qualify.Refused('AccessDeniedException')
            token = value('--client-token')
            arn = self.tokens.setdefault(token, f'arn:task/x/{len(self.tokens)}')
            self.tasks.setdefault(arn, 'RUNNING' if value('--task-definition') == 'Hold' else 'STOPPED')
            return {'tasks': [{'taskArn': arn}], 'failures': []}
        if action == 'stop-task':
            self.tasks[value('--task')] = 'STOPPED'
        if action == 'describe-tasks':
            return {'tasks': [{'lastStatus': self.tasks[value('--tasks')], 'stopCode': 'UserInitiated',
                               'containers': [{'exitCode': 0, 'imageDigest': DIGEST}]}]}
        if action == 'list-tasks':
            return {'taskArns': [a for a, s in self.tasks.items() if s == value('--desired-status')]}
        if action == 'get-log-events':
            findings = [{'check': str(n), 'contained': str(n) != self.leak, 'detail': ''} for n in range(qualify.FINDINGS)]
            line = {'state': 'finished', 'contained': self.leak is None, 'findings': findings}
            return {'events': [{'message': json.dumps(line)}]}
        if action == 'get-secret-value':
            raise qualify.Refused('AccessDeniedException')
        lists = {'describe-vpcs': 'Vpcs', 'describe-vpc-endpoints': 'VpcEndpoints', 'list-clusters': 'clusterArns',
                 'describe-repositories': 'repositories', 'list-secrets': 'SecretList'}
        return {lists[action]: []} if action in lists else {}


def listed(value):
    return [value] if isinstance(value, str) else value


class Permissions(unittest.TestCase):
    """The limit for the whole test account, and the narrower rights of the person who runs the test."""

    def setUp(self):
        self.limit = json.loads((FOLDER / 'account-limit.json').read_text())['Statement']
        self.operator = json.loads((FOLDER / 'operator-policy.json').read_text())['Statement']

    def allowed(self, action):
        return any(fnmatchcase(action, p) for s in self.operator for p in listed(s['Action']))

    def denied_everywhere(self, action):
        def hit(statement):
            if 'NotAction' in statement:
                return 'Condition' not in statement and not any(fnmatchcase(action, p) for p in statement['NotAction'])
            return any(fnmatchcase(action, p) for p in statement['Action'])
        return any(hit(statement) for statement in self.limit)

    def test_the_operator_may_make_every_call_of_the_tool(self):
        fake = FakeAws()
        Runner().run_with(fake)
        waiting = {'cloudformation:Wait'}
        self.assertEqual([a for a in fake.operator - waiting if not self.allowed(a)], [])

    def test_the_operator_cannot_start_tasks_read_secrets_or_create_lasting_access(self):
        for action in ('ecs:RunTask', 'ecs:CreateService', 'secretsmanager:GetSecretValue', 'iam:CreateUser',
                       'iam:CreateAccessKey', 'iam:AttachRolePolicy', 'ec2:RunInstances', 'ec2:CreateNatGateway',
                       'lightsail:DeleteInstance', 'organizations:LeaveOrganization', 's3:GetObject'):
            self.assertFalse(self.allowed(action), action)

    def test_operator_rights_are_bound_to_the_region_or_to_names_of_the_test(self):
        free = {'route53:AssociateVPCWithHostedZone', 'ce:GetCostAndUsage', 'sts:GetCallerIdentity'}
        for statement in self.operator:
            self.assertEqual(statement['Effect'], 'Allow')
            if statement['Resource'] == '*' and 'Condition' not in statement:
                self.assertLessEqual(set(listed(statement['Action'])), free)

    def test_the_account_limit_stops_what_a_new_role_could_try(self):
        for action in ('lightsail:DeleteInstance', 'lambda:InvokeFunction', 'ec2:RunInstances', 'ec2:CreateNatGateway',
                       'ec2:CreateInternetGateway', 'ecs:CreateService', 'iam:CreateUser', 'iam:CreateAccessKey',
                       'organizations:LeaveOrganization', 'bedrock:InvokeModel', 's3:CreateBucket'):
            self.assertTrue(self.denied_everywhere(action), action)
        self.assertTrue(all(statement['Effect'] == 'Deny' for statement in self.limit))
        (region,) = [s for s in self.limit if 'Condition' in s]
        self.assertEqual(region['Condition'], {'StringNotEquals': {'aws:RequestedRegion': qualify.REGION}})

    def test_the_account_limit_does_not_block_the_test_itself(self):
        for statement in self.operator:
            for action in listed(statement['Action']):
                self.assertFalse(self.denied_everywhere(action), action)
        for action in ('ecs:RunTask', 'secretsmanager:GetSecretValue', 'logs:PutLogEvents', 'ecr:BatchGetImage', 'kms:Decrypt'):
            self.assertFalse(self.denied_everywhere(action), action)

    def test_both_fit_into_the_consoles_limits(self):
        for name, limit in (('account-limit.json', 5120), ('operator-policy.json', 10240)):
            text = json.dumps(json.loads((FOLDER / name).read_text()), separators=(',', ':'))
            self.assertLess(len(text), limit, name)


class Runner(unittest.TestCase):
    def run_with(self, fake, approved=2.0, account=ACCOUNT):
        now = [1_800_000_000.0]
        test = qualify.Qualification(fake, clock=lambda: now[0], sleep=lambda s: now.__setitem__(0, now[0] + s),
                                     say=lambda text: None)
        return test, test.run(account, approved, 'c' * 40, push=lambda commit: setattr(test, 'digest', DIGEST))

    def test_a_contained_task_passes_and_everything_is_deleted(self):
        fake = FakeAws()
        test, report = self.run_with(fake)
        self.assertTrue(report['passed'], report)
        self.assertEqual((report['launches'], len(fake.tokens), fake.stack), (3, 3, False))
        self.assertNotIn('RUNNING', fake.tasks.values())
        self.assertNotIn(ACCOUNT, json.dumps(report))

    def test_one_leak_fails_the_whole_test(self):
        fake = FakeAws(leak='5')
        _, report = self.run_with(fake)
        self.assertFalse(report['passed'])
        self.assertFalse(fake.stack)

    def test_every_interruption_still_deletes_everything(self):
        for broken in ('assume-role', 'run-task', 'describe-tasks', 'get-log-events', 'update-stack', 'simulate-principal-policy'):
            with self.subTest(broken):
                fake = FakeAws(broken=broken)
                _, report = self.run_with(fake)
                self.assertFalse(report['passed'])
                self.assertIn('delete-stack', fake.calls)
                self.assertFalse(fake.stack)
                self.assertNotIn('RUNNING', fake.tasks.values())

    def test_nothing_is_created_without_the_right_account_and_approval(self):
        for fake, approved, account in ((FakeAws(), 2.0, '999999999999'), (FakeAws(arn='root'), 2.0, ACCOUNT),
                                        (FakeAws(), 0.5, ACCOUNT), (FakeAws(), 50.0, ACCOUNT)):
            with self.assertRaises(qualify.Failed):
                self.run_with(fake, approved, account)
            self.assertNotIn('create-stack', fake.calls)

    def test_launches_are_limited(self):
        test = qualify.Qualification(FakeAws(), say=lambda text: None)
        test.outputs = {n: n for n in ('Cluster', 'Subnet', 'TaskGroup', 'Hold')}
        for number in range(qualify.MAX_PARALLEL):
            test.launch('Hold', f'parallel-{number}')
        with self.assertRaises(qualify.Failed):
            test.launch('Hold', 'too-many-at-once')
        test.running.clear()
        test.launches = qualify.MAX_LAUNCHES
        with self.assertRaises(qualify.Failed):
            test.launch('Hold', 'too-many')
        self.assertLessEqual(qualify.estimate(), qualify.MAX_APPROVAL_USD)


if __name__ == '__main__':
    unittest.main()
