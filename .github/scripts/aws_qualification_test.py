"""Offline checks of the AWS isolation test: its template, its limits and its clean-up."""
from fnmatch import fnmatchcase
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import unittest

FOLDER = Path(__file__).resolve().parents[2] / 'deploy/aws-qualification'
spec = importlib.util.spec_from_file_location('qualify', FOLDER / 'qualify.py')
qualify = importlib.util.module_from_spec(spec)
spec.loader.exec_module(qualify)
ACCOUNT = '123456789012'
DIGEST = 'sha256:' + 'a' * 64
CONTROLLER, CERTIFICATE = '[2001:db8:1::7]:8444', 'c' * 64
WORKER_CONTROLLER = json.loads((FOLDER.parent / 'aws-worker/controller-policy.json').read_text())['Statement']
OPERATOR = json.loads((FOLDER / 'operator-policy.json').read_text())['Statement']
LIMIT = json.loads((FOLDER / 'permissions-boundary.json').read_text())['Statement']


class Template(unittest.TestCase):
    def setUp(self):
        self.text = (FOLDER / 'template.json').read_text()
        self.resources = json.loads(self.text)['Resources']

    def of(self, kind):
        return {name: r['Properties'] for name, r in self.resources.items() if r['Type'] == kind}

    def test_the_only_way_out_leads_to_one_port_of_one_address(self):
        kinds = {r['Type'] for r in self.resources.values()}
        for kind in ('InternetGateway', 'NatGateway', 'EIP', 'VPCPeeringConnection'):
            self.assertNotIn(f'AWS::EC2::{kind}', kinds)
        group = self.of('AWS::EC2::SecurityGroup')['TaskGroup']
        self.assertNotIn('SecurityGroupIngress', group)
        self.assertEqual([(r['ToPort'], 'CidrIp' in r) for r in group['SecurityGroupEgress']], [(443, False)])
        only = {'Fn::Sub': '${ControllerAddress}/128'}
        (route,) = self.of('AWS::EC2::Route').values()
        self.assertEqual({k: v for k, v in route.items() if k != 'RouteTableId'},
                         {'DestinationIpv6CidrBlock': only, 'EgressOnlyInternetGatewayId': {'Ref': 'WayOut'}})
        self.assertEqual(len(self.of('AWS::EC2::EgressOnlyInternetGateway')), 1)
        egress = self.of('AWS::EC2::SecurityGroupEgress')
        self.assertEqual(set(egress), {'TaskToEndpoints', 'TaskToController'})
        self.assertEqual(egress['TaskToEndpoints']['DestinationSecurityGroupId'], {'Ref': 'EndpointGroup'})
        self.assertEqual(egress['TaskToController'], {
            'GroupId': {'Ref': 'TaskGroup'}, 'IpProtocol': 'tcp', 'FromPort': {'Ref': 'ControllerPort'},
            'ToPort': {'Ref': 'ControllerPort'}, 'CidrIpv6': only})
        rules = self.of('AWS::Route53Resolver::FirewallRuleGroup')['NameRules']['FirewallRules']
        allow, block = sorted(rules, key=lambda r: r['Priority'])
        self.assertEqual((allow['Action'], block['Action']), ('ALLOW', 'BLOCK'))
        # S3 names lead to a shared name of AWS. Without this, tasks cannot load their image.
        self.assertEqual(allow['FirewallDomainRedirectionAction'], 'TRUST_REDIRECTION_DOMAIN')
        self.assertNotIn('FirewallDomainRedirectionAction', block)
        names = self.of('AWS::Route53Resolver::FirewallDomainList')
        self.assertTrue(all(name.endswith('.eu-central-1.amazonaws.com') for name in names['AllowedNames']['Domains']))
        self.assertEqual(names['AllNames']['Domains'], ['*'])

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
        resources = json.loads(qualify.Qualification(FakeAws()).template())['Resources'].values()
        roles = [p['PolicyDocument'] for r in resources if r['Type'] == 'AWS::IAM::Role'
                 for p in r['Properties'].get('Policies', [])]
        for document in roles + [p['PolicyDocument'] for p in self.of('AWS::IAM::Policy').values()]:
            for rule in document['Statement']:
                actions = [rule['Action']] if isinstance(rule['Action'], str) else rule['Action']
                if rule['Effect'] == 'Allow':
                    self.assertFalse(any('*' in action for action in actions))
                    if rule['Resource'] == '*':
                        wide.update(actions)
        self.assertEqual(wide, {'ecr:GetAuthorizationToken', 'ecs:ListTasks', 'ecs:DescribeTaskDefinition',
                                # In the policy of the product, where AWS offers nothing narrower.
                                'ecs:DeregisterTaskDefinition', 'ecs:ListTaskDefinitions', 'sts:GetCallerIdentity'})

    def test_the_first_step_creates_only_what_is_free_and_has_no_way_out(self):
        self.assertEqual({n for n, r in self.resources.items() if r.get('Condition') != 'Ready'},
                         {'Repository', 'Vpc', 'VpcAddresses', 'Subnet'})

    def test_the_sent_template_contains_the_policy_of_the_product(self):
        text = qualify.Qualification(FakeAws()).template()
        self.assertLess(len(text.encode()), 51200, 'the AWS limit for a template in the request')
        self.assertNotIn('Rolvya::File', text)
        policies = json.loads(text)['Resources']['WorkerControllerRole']['Properties']['Policies']
        self.assertEqual(policies[0]['PolicyDocument']['Statement'], WORKER_CONTROLLER)
        self.assertEqual([s['Effect'] for s in policies[1]['PolicyDocument']['Statement']], ['Deny'])


class FakeAws:
    """Answers like AWS for one account; remembers what exists."""

    def __init__(self, account=ACCOUNT, arn='assumed-role/admin/me', leak=None, broken=None, wide=False, stuck=None,
                 clusters=(), ipv6='enabled', limit=True, reason='Bootstrap(Integrity)', slow=0, loose=False):
        self.wide, self.stuck, self.others, self.ipv6, self.limit = wide, stuck, list(clusters), ipv6, limit
        self.account, self.arn, self.leak, self.broken = account, arn, leak, broken
        self.reason, self.slow, self.loose = reason, slow, loose
        self.stack, self.tasks, self.tokens, self.calls = None, {}, {}, []
        self.operator, self.product = set(), set()
        self.roles, self.secrets, self.definitions, self.policies = {}, {}, {}, {}

    def __call__(self, *arguments, credentials=None, stdin=None):
        service, action = arguments[:2]
        self.calls.append(action)
        value = lambda flag: arguments[arguments.index(flag) + 1]
        by_product = credentials and credentials['AWS_ACCESS_KEY_ID'] == 'WorkerControllerRole'
        if action == self.broken:
            raise qualify.Refused('ServerException')
        found = self.attempt(action, value, arguments, by_product)
        name = service + ':' + ''.join(word.capitalize() for word in action.split('-'))
        if credentials is None:
            self.operator.add(name)
        elif by_product:
            self.product.add(name)
        return self.other(action, value, arguments, credentials) if found is None else found

    def attempt(self, action, value, arguments, by_product):
        """Resources of one attempt, as strict as AWS where the tool relies on it."""
        missing = qualify.Refused('NoSuchEntity')
        if action == 'create-role':
            if not value('--permissions-boundary').endswith('/rolvya-attempt-boundary') and not self.loose:
                raise qualify.Refused('AccessDenied')
            name = value('--role-name')
            if name in self.roles:
                raise qualify.Refused('EntityAlreadyExists')
            self.roles[name] = {'Arn': f"arn:aws:iam::{self.account}:role{value('--path')}{name}",
                                'PermissionsBoundary': {'PermissionsBoundaryArn': value('--permissions-boundary')},
                                'AssumeRolePolicyDocument': json.loads(value('--assume-role-policy-document'))}
            return {}
        if action in ('get-role', 'delete-role', 'put-role-policy', 'get-role-policy', 'delete-role-policy',
                      'list-role-policies', 'list-attached-role-policies'):
            name = value('--role-name')
            if name == 'WorkerControllerRole' and action == 'get-role':
                return {'Role': {'RoleId': 'AROAEXAMPLEEXAMPLE123'}}
            if name not in self.roles:
                # AWS does not know the path of a missing role and checks the right for the bare name.
                policy = WORKER_CONTROLLER if by_product else OPERATOR
                word = 'iam:' + ''.join(w.capitalize() for w in action.split('-'))
                bare = f'arn:aws:iam::{self.account}:role/{name}'
                for statements in (policy, LIMIT):
                    if not any(s['Effect'] == 'Allow' and any(fnmatchcase(word, a) for a in listed(s['Action']))
                               and any(fnmatchcase(bare, r) for r in listed(s['Resource'])) for s in statements):
                        raise qualify.Refused('AccessDenied')
                raise missing
            if action == 'get-role':
                return {'Role': self.roles[name]}
            if action == 'list-attached-role-policies':
                return {'AttachedPolicies': []}
            if action == 'list-role-policies':
                return {'PolicyNames': [n for r, n in self.policies if r == name]}
            if action == 'delete-role':
                if any(r == name for r, _ in self.policies):
                    raise qualify.Refused('DeleteConflict')
                del self.roles[name]
                return {}
            key = name, value('--policy-name')
            if action == 'put-role-policy':
                self.policies[key] = json.loads(value('--policy-document'))
                return {}
            if key not in self.policies:
                raise missing
            if action == 'get-role-policy':
                return {'PolicyDocument': self.policies[key]}
            del self.policies[key]
            return {}
        if action == 'create-secret':
            self.secrets[value('--name')] = {'ARN': f"arn:aws:secretsmanager:eu-central-1:{self.account}:secret:"
                                                    f"{value('--name')}-AbCdEf"}
            return {}
        if '--secret-id' in arguments and 'rolvya/attempt/' in value('--secret-id') and action != 'get-secret-value':
            name = next((n for n in self.secrets if n in value('--secret-id')), None)
            if name is None:
                raise qualify.Refused('ResourceNotFoundException')
            if action == 'delete-secret':
                del self.secrets[name]
                return {}
            if action == 'describe-secret':
                return {'ARN': self.secrets[name]['ARN']}
            if action == 'validate-resource-policy':
                return {'PolicyValidationPassed': True}
            if action == 'put-resource-policy':
                assert '--block-public-policy' in arguments
                self.secrets[name]['policy'] = value('--resource-policy')
            if action == 'get-resource-policy':
                return {'ResourcePolicy': self.secrets[name]['policy']}
            return {}
        if action == 'register-task-definition':
            made = json.loads(value('--cli-input-json'))
            if self.slow:  # a new role is not known at once
                self.slow -= 1
                raise qualify.Refused('ClientException')
            arn = f"arn:aws:ecs:eu-central-1:{self.account}:task-definition/{made['family']}:1"
            self.definitions[arn] = made, 'ACTIVE'
            return {'taskDefinition': {'taskDefinitionArn': arn}}
        if action == 'describe-task-definition':
            made = dict(self.definitions[value('--task-definition')][0])
            return {'tags': made.pop('tags'), 'taskDefinition': made}
        if action == 'list-task-definitions':
            return {'taskDefinitionArns': [a for a, (d, s) in self.definitions.items()
                                           if d['family'] == value('--family-prefix') and s == value('--status')]}
        if action == 'list-task-definition-families':
            return {'families': [d['family'] for d, _ in self.definitions.values()
                                 if d['family'].startswith(value('--family-prefix'))]}
        if action == 'list-secrets' and 'Key=name,' in value('--filters'):
            return {'SecretList': [{'Name': n} for n in self.secrets]}
        if action == 'deregister-task-definition':
            arn = value('--task-definition')
            self.definitions[arn] = self.definitions[arn][0], 'INACTIVE'
            return {}
        if action == 'delete-task-definitions':
            for arn in arguments[arguments.index('--task-definitions') + 1:]:
                assert self.definitions.pop(arn)[1] == 'INACTIVE'
            return {}
        return None

    def other(self, action, value, arguments, credentials):
        if action == 'get-caller-identity':
            return {'Account': self.account, 'Arn': f'arn:aws:sts::{self.account}:{self.arn}'}
        if action == 'get-instances' and not self.wide:
            raise qualify.Refused('AccessDeniedException')
        if action == 'get-policy' and not self.limit:
            raise qualify.Refused('NoSuchEntity')
        if action == 'list-account-settings':
            return {'settings': [{'name': 'dualStackIPv6', 'value': self.ipv6}]}
        if action == 'describe-managed-prefix-lists':
            return {'PrefixLists': [{'PrefixListId': 'pl-1234'}]}
        if action == 'create-stack':
            self.stack = 'CREATE_COMPLETE', ('Registry', 'Vpc', 'Subnet')
        if action == 'update-stack':
            self.parameters = dict(a.split(',', 1) for a in arguments if a.startswith('ParameterKey='))
            self.stack = 'UPDATE_COMPLETE', ('Registry', 'Vpc', 'Subnet', 'Cluster', 'TaskGroup', 'ControllerRole', 'TaskRoleA',
                                             'TaskRoleB', 'CheckA', 'CheckB', 'Hold', 'SecretA', 'WorkerControllerRole',
                                             'ExecutionRole', 'VerifierExecutionRole')
            self.template = json.loads(value('--template-body'))
        if action == 'delete-stack':
            self.stack = None
        if action == 'describe-stacks':
            if not self.stack:
                raise qualify.Refused('ValidationError', 'Stack does not exist')
            status, names = self.stack
            values = {n: n for n in names}
            if 'ExecutionRole' in values:
                values['ExecutionRole'] = f'arn:aws:iam::{self.account}:role/rolvya/execution/rolvya-qualification-x'
            return {'Stacks': [{'StackStatus': status,
                                'Outputs': [{'OutputKey': n, 'OutputValue': v} for n, v in values.items()]}]}
        if action == 'describe-vpcs' and '--vpc-ids' in arguments:
            block = {'Ipv6CidrBlock': '2001:db8:5:1a00::/56', 'Ipv6CidrBlockState': {'State': 'associated'}}
            return {'Vpcs': [{'Ipv6CidrBlockAssociationSet': [block]}]}
        if action == 'list-clusters':
            own = ['arn:x:cluster/rolvya-workers'] if self.stack and 'Cluster' in self.stack[1] else []
            return {'clusterArns': self.others + own}
        if action == 'assume-role':
            return {'Credentials': {'AccessKeyId': value('--role-arn'), 'SecretAccessKey': 's', 'SessionToken': 't',
                                    'Expiration': '2027-01-15T08:55:00+00:00'}}
        if action == 'simulate-principal-policy':
            names = arguments[arguments.index('--action-names') + 1:]
            return {'EvaluationResults': [{'EvalActionName': n, 'EvalDecision': 'implicitDeny'} for n in names]}
        if action == 'run-task':
            if '--overrides' in arguments:
                raise qualify.Refused('AccessDeniedException')
            assert credentials, 'only a role of the test starts tasks'
            definition = value('--task-definition')
            token = value('--client-token')
            arn = self.tokens.setdefault(token, f'arn:task/x/{len(self.tokens)}')
            self.tasks.setdefault(arn, 'RUNNING' if definition == 'Hold' else 'STOPPED')
            return {'tasks': [{'taskArn': arn}], 'failures': []}
        if action == 'stop-task':
            self.tasks[value('--task')] = 'STOPPED'
        if action == 'describe-tasks' and self.stuck:
            return {'tasks': [{'lastStatus': 'STOPPED', 'stopCode': 'TaskFailedToStart', 'stoppedReason': self.stuck}]}
        if action == 'describe-tasks':
            of_product = credentials['AWS_ACCESS_KEY_ID'] == 'WorkerControllerRole'
            return {'tasks': [{'lastStatus': self.tasks[value('--tasks')], 'stopCode': 'UserInitiated',
                               'startedAt': '2026-12-29T12:00:00+00:00',
                               'containers': [{'exitCode': 66 if of_product else 0, 'imageDigest': DIGEST}]}]}
        if action == 'list-tasks':
            return {'taskArns': [a for a, s in self.tasks.items() if s == value('--desired-status')]}
        if action == 'get-log-events':
            purpose = value('--log-stream-name').split('/')[0]
            if purpose in qualify.COMMANDS:
                event = {'coding': 'coding_worker', 'verifier': 'coding_verifier'}[purpose]
                line = {'schema': 1, 'event': event, 'state': 'stopped', 'reason': self.reason}
                return {'events': [{'message': json.dumps(line)}]}
            findings = [{'check': str(n), 'contained': str(n) != self.leak, 'detail': ''} for n in range(qualify.FINDINGS)]
            line = {'state': 'finished', 'contained': self.leak is None, 'findings': findings}
            return {'events': [{'message': json.dumps(line)}]}
        if action == 'get-secret-value':
            raise qualify.Refused('AccessDeniedException')
        lists = {'describe-vpcs': 'Vpcs', 'describe-vpc-endpoints': 'VpcEndpoints', 'list-secrets': 'SecretList',
                 'describe-egress-only-internet-gateways': 'EgressOnlyInternetGateways',
                 'describe-repositories': 'repositories'}
        return {lists[action]: []} if action in lists else {}


def listed(value):
    return [value] if isinstance(value, str) else value


class Permissions(unittest.TestCase):
    """The limit for the user and for every role of the test, and the narrower rights of the user."""
    LIMIT = 'arn:aws:iam::*:policy/rolvya-test-boundary'
    NARROWER = 'arn:aws:iam::*:policy/rolvya-attempt-boundary'

    def setUp(self):
        self.limit = json.loads((FOLDER / 'permissions-boundary.json').read_text())['Statement']
        self.operator = json.loads((FOLDER / 'operator-policy.json').read_text())['Statement']

    @staticmethod
    def matching(statements, effect, action):
        return [s for s in statements if s['Effect'] == effect and any(fnmatchcase(action, p) for p in listed(s['Action']))]

    def possible(self, action):
        """Whether the limit leaves an action open at all."""
        denied = [s for s in self.matching(self.limit, 'Deny', action) if 'Condition' not in s]
        return bool(self.matching(self.limit, 'Allow', action)) and not denied

    def test_the_operator_may_make_every_call_of_the_tool(self):
        fake = FakeAws()
        Runner().run_with(fake)
        Runner().trial_with(fake, '')
        for action in fake.operator - {'cloudformation:Wait', 'lightsail:GetInstances'}:
            self.assertTrue(self.matching(self.operator, 'Allow', action), action)

    def test_the_policy_of_the_product_and_the_limit_allow_every_call_of_its_part(self):
        fake = FakeAws()
        Runner().run_with(fake)
        self.assertGreater(len(fake.product), 20)
        for action in fake.product - {'secretsmanager:GetSecretValue'}:
            self.assertTrue(self.matching(WORKER_CONTROLLER, 'Allow', action), action)
            self.assertTrue(self.possible(action), action)

    def test_an_attempt_can_decrypt_its_secret_only_through_the_secrets_service(self):
        limit = json.loads((FOLDER.parent / 'aws-worker/attempt-boundary.json').read_text())['Statement']
        # AWS decrypts with the rights of the reader, so an explicit refusal here would stop the read.
        (nothing_else,) = [s for s in limit if s['Effect'] == 'Deny']
        self.assertEqual(set(nothing_else['NotAction']), {'kms:Decrypt', 'secretsmanager:GetSecretValue'})
        (decrypt,) = [s for s in limit if s.get('Action') == 'kms:Decrypt']
        self.assertEqual(decrypt['Condition'],
                         {'StringEquals': {'kms:ViaService': 'secretsmanager.eu-central-1.amazonaws.com'}})

    def test_the_operator_cannot_start_tasks_read_secrets_or_reach_other_systems(self):
        for action in ('ecs:RunTask', 'ecs:CreateService', 'secretsmanager:GetSecretValue', 'iam:CreateUser',
                       'iam:CreateAccessKey', 'iam:AttachRolePolicy', 'ec2:RunInstances', 'ec2:CreateNatGateway',
                       'lightsail:GetInstances', 'lightsail:DeleteInstance', 's3:GetObject'):
            self.assertFalse(self.matching(self.operator, 'Allow', action), action)

    def test_operator_rights_are_bound_to_the_region_or_to_names_of_the_test(self):
        free = {'route53:AssociateVPCWithHostedZone', 'ce:GetCostAndUsage', 'sts:GetCallerIdentity',
                'signin:AuthorizeOAuth2Access', 'signin:CreateOAuth2Token'}
        routes = [s for s in self.operator if 'ec2:CreateRoute' in listed(s['Action'])]
        self.assertEqual([s['Condition']['StringEquals'].get('aws:ResourceTag/rolvya') for s in routes], ['qualification'])
        for statement in self.operator:
            self.assertEqual(statement['Effect'], 'Allow')
            if statement['Resource'] == '*' and 'Condition' not in statement:
                self.assertLessEqual(set(listed(statement['Action'])), free)

    def test_no_role_can_exist_without_the_limit(self):
        for action in ('iam:CreateRole', 'iam:PutRolePolicy', 'iam:AttachRolePolicy'):
            conditions = [s.get('Condition') for s in self.matching(self.limit, 'Deny', action)]
            self.assertIn({'ArnNotLike': {'iam:PermissionsBoundary': [self.LIMIT, self.NARROWER]}}, conditions, action)
        for action in ('iam:CreateRole', 'iam:PutRolePolicy'):
            (allowed,) = self.matching(self.operator, 'Allow', action)
            self.assertEqual(allowed['Condition'], {'ArnLike': {'iam:PermissionsBoundary': self.LIMIT}})
        for resource in json.loads((FOLDER / 'template.json').read_text())['Resources'].values():
            if resource['Type'] == 'AWS::IAM::Role':
                self.assertEqual(resource['Properties']['PermissionsBoundary'],
                                 {'Fn::Sub': 'arn:aws:iam::${AWS::AccountId}:policy/rolvya-test-boundary'})
        for statement in self.limit:
            if statement['Effect'] == 'Allow' and any(a.startswith(('iam:', 'sts:Assume')) for a in statement['Action']):
                self.assertNotEqual(statement['Resource'], '*')

    def test_the_limit_stops_what_a_new_role_could_try(self):
        for action in ('lightsail:GetInstances', 'lightsail:DeleteInstance', 'lambda:InvokeFunction', 'ec2:RunInstances',
                       'ec2:CreateNatGateway', 'ec2:CreateInternetGateway', 'ecs:CreateService', 'iam:CreateUser',
                       'iam:CreateAccessKey', 'iam:PutUserPolicy', 'iam:CreatePolicyVersion', 'iam:SetDefaultPolicyVersion',
                       'iam:DeleteRolePermissionsBoundary', 'iam:DeleteUserPermissionsBoundary',
                       'organizations:CreateOrganization', 'bedrock:InvokeModel', 's3:CreateBucket'):
            self.assertFalse(self.possible(action), action)

    def test_the_limit_does_not_block_the_test_itself(self):
        roles = ('ecs:RunTask', 'iam:PassRole', 'secretsmanager:GetSecretValue', 'logs:CreateLogStream', 'logs:PutLogEvents',
                 'ecr:BatchGetImage', 'kms:Decrypt')
        for action in [a for s in self.operator for a in listed(s['Action'])] + list(roles):
            self.assertTrue(self.possible(action), action)

    def test_both_fit_into_a_managed_policy(self):
        for name in ('permissions-boundary.json', 'operator-policy.json'):
            text = json.dumps(json.loads((FOLDER / name).read_text()), separators=(',', ':'))
            self.assertLess(len(text), 6144, name)


class Runner(unittest.TestCase):
    def run_with(self, fake, approved=2.5, account=ACCOUNT, prepare=True, controller=CONTROLLER):
        now = [1_800_000_000.0]
        test = qualify.Qualification(fake, clock=lambda: now[0], sleep=lambda s: now.__setitem__(0, now[0] + s),
                                     say=lambda text: None)
        if prepare:
            self.assertEqual(test.prepare(ACCOUNT), '2001:db8:5:1a00::/56')
        return test, test.run(account, approved, 'c' * 40, controller, CERTIFICATE,
                              push=lambda commit: test.digests.update(dict.fromkeys(qualify.IMAGES, DIGEST)))

    def test_a_contained_task_passes_and_everything_is_deleted(self):
        fake = FakeAws()
        test, report = self.run_with(fake)
        self.assertTrue(report['passed'], report)
        self.assertEqual((report['launches'], len(fake.tokens), fake.stack), (5, 5, None))
        self.assertEqual((fake.roles, fake.secrets, fake.definitions, fake.policies), ({}, {}, {}, {}))
        self.assertNotIn('RUNNING', fake.tasks.values())
        self.assertNotIn(ACCOUNT, json.dumps(report))
        self.assertEqual(fake.parameters['ParameterKey=ControllerAddress'], 'ParameterValue=2001:db8:1::7')
        self.assertEqual(fake.parameters['ParameterKey=ControllerPort'], 'ParameterValue=8444')

    def test_one_leak_fails_the_whole_test(self):
        fake = FakeAws(leak='5')
        _, report = self.run_with(fake)
        self.assertFalse(report['passed'])
        self.assertFalse(fake.stack)

    def test_a_task_that_cannot_start_is_explained_without_the_account(self):
        fake = FakeAws(stuck=f'CannotPullContainerError: {ACCOUNT}.dkr.ecr: no such host')
        _, report = self.run_with(fake)
        self.assertFalse(report['passed'])
        self.assertIn('no such host', report['problem'])
        self.assertNotIn(ACCOUNT, json.dumps(report))
        self.assertFalse(fake.stack)

    def test_every_interruption_still_deletes_everything(self):
        for broken in ('assume-role', 'run-task', 'create-role', 'create-secret', 'register-task-definition',
                       'put-secret-value', 'describe-tasks', 'get-log-events', 'update-stack', 'simulate-principal-policy'):
            with self.subTest(broken):
                fake = FakeAws(broken=broken)
                _, report = self.run_with(fake)
                self.assertFalse(report['passed'])
                self.assertIn('delete-stack', fake.calls)
                self.assertFalse(fake.stack)
                self.assertNotIn('RUNNING', fake.tasks.values())
                self.assertEqual((fake.roles, fake.secrets, fake.definitions), ({}, {}, {}))

    def test_a_program_that_stops_elsewhere_fails_the_test(self):
        # Unconfined: Fargate refuses the filter. AccessDenied: the limit of the role is too narrow.
        for reason in ('Unconfined', 'Bootstrap(AccessDenied)', None):
            _, report = self.run_with(FakeAws(reason=reason))
            failed = [r['test'] for r in report['results'] if not r['passed']]
            self.assertEqual(failed, ['the coding program reads its labels and secret',
                                      'the verifier program reads its labels and secret'])
            self.assertFalse(report['passed'])

    def test_a_role_without_the_narrow_limit_fails_the_test(self):
        fake = FakeAws(loose=True)
        _, report = self.run_with(fake)
        self.assertFalse(report['passed'])
        self.assertEqual((fake.roles, fake.stack), ({}, None))

    def test_a_slow_role_is_waited_for_and_measured(self):
        _, report = self.run_with(FakeAws(slow=2))
        self.assertTrue(report['passed'], report)
        self.assertEqual(report['results'][-2]['seconds'], {'ecs register-task-definition': 10})

    def test_an_interrupted_preparation_can_be_deleted(self):
        fake = FakeAws()
        test = qualify.Qualification(fake, say=lambda text: None)
        test.prepare(ACCOUNT)
        test.delete()
        self.assertIsNone(fake.stack)
        self.assertNotIn('stop-task', fake.calls)

    def test_a_cluster_of_somebody_else_is_never_touched(self):
        fake = FakeAws(clusters=['arn:x:cluster/rolvya-workers'])
        fake.tasks['arn:task/x/real'] = 'RUNNING'
        test = qualify.Qualification(fake, say=lambda text: None)
        with self.assertRaises(qualify.Failed):
            test.prepare(ACCOUNT)
        test.delete()
        self.assertEqual(fake.tasks['arn:task/x/real'], 'RUNNING')

    def test_nothing_is_created_without_the_right_account_and_approval(self):
        for fake, approved, account in ((FakeAws(), 2.5, '999999999999'), (FakeAws(arn='root'), 2.5, ACCOUNT),
                                        (FakeAws(wide=True), 2.5, ACCOUNT), (FakeAws(), 0.5, ACCOUNT),
                                        (FakeAws(), 50.0, ACCOUNT), (FakeAws(), 2.5, ACCOUNT)):
            with self.assertRaises(qualify.Failed):
                self.run_with(fake, approved, account, prepare=False)
            self.assertNotIn('update-stack', fake.calls)
        for fake in (FakeAws(arn='root'), FakeAws(wide=True), FakeAws(ipv6='disabled'), FakeAws(limit=False)):
            with self.assertRaises(qualify.Failed):
                qualify.Qualification(fake, say=lambda text: None).prepare(ACCOUNT)
            self.assertNotIn('create-stack', fake.calls)

    def test_a_controller_is_one_exact_ipv6_address_and_port(self):
        self.assertEqual(qualify.controller_address(CONTROLLER), ('2001:db8:1::7', 8444))
        for text in ('[::]:8444', '[::1]:8444', '[fe80::1]:8444', '[ff02::1]:8444', '[2001:db8:0::7]:8444', '192.0.2.1:8444',
                     '[2001:db8::/32]:8444', '[2001:db8::7]:443', '[2001:db8::7]:99999', '[2001:db8::7]', 'controller:8444'):
            with self.assertRaises(qualify.Failed, msg=text):
                qualify.controller_address(text)

    def trial_with(self, fake, program, approved=2.5, seed=lambda: None):
        test = qualify.Qualification(fake, say=lambda text: None)
        test.prepare(ACCOUNT)

        def push(commit):
            test.digests.update(coding=DIGEST, verifier='sha256:' + 'b' * 64)
            test.shell = 'd' * 64
            seed()
        return test.trial(ACCOUNT, approved, 'c' * 40, CONTROLLER, [sys.executable, '-c', program], push=push)

    @staticmethod
    def sets(fake, *tags, lost=()):
        """What a trial program left at AWS; `lost` has only a role."""
        for tag in tags + lost:
            name = f'rolvya-attempt-{tag}'
            fake.roles[name] = {}
            fake.policies[name, 'read-own-secret'] = {}
            if tag in tags:
                fake.secrets[f'rolvya/attempt/{tag}'] = {'ARN': f'rolvya/attempt/{tag}'}
                fake.definitions[f'arn:{name}:1'] = {'family': name}, 'ACTIVE'

    def test_a_trial_gets_one_short_session_and_the_shape_that_it_expects(self):
        fake = FakeAws()
        with tempfile.TemporaryDirectory() as folder:
            seen = Path(folder) / 'input'
            report = self.trial_with(fake, f'''
import json, sys
open({str(seen)!r}, 'w').write(sys.stdin.read())
print('running 1 test')
print('test live ... ' + json.dumps({{"attempt": "rolvya-attempt-" + "1" * 32}}))
print(json.dumps({{"passed": True, "launches": 4, "seconds_to_start": [12, 13, 14, 15], "halted": None, "memory": "",
                  "outcome": "Ok([true, false])", "exits": [["coding", 0], ["verifier", 81]]}}))
''')
            given = json.loads(seen.read_text())
        self.assertTrue(report['passed'], report)
        self.assertEqual((report['launches'], fake.stack), (4, None))
        # A failed run must say why its tasks stopped.
        self.assertEqual(report['results'][0]['exits'], [['coding', 0], ['verifier', 81]])
        expected = json.loads((FOLDER / 'trial.json').read_text())
        shape = lambda v: {k: shape(x) for k, x in v.items()} if isinstance(v, dict) else type(v)
        self.assertEqual(shape(given), shape(expected))
        for name in ('address', 'port', 'workers', 'boundary', 'shell_sha256', 'controller_role_id'):
            self.assertEqual(given['settings'][name], expected['settings'][name])
        # Another image and another start role for the verifier.
        for name in ('image', 'execution_role'):
            self.assertNotEqual(given['settings']['worker'][name], given['settings']['verifier'][name])
        self.assertNotIn('SessionToken', json.dumps(report))
        self.assertNotIn(ACCOUNT, json.dumps(report))
        # The program makes its own certificate and launches by itself.
        self.assertEqual(fake.parameters['ParameterKey=CertificateDigest'], 'ParameterValue=')
        self.assertNotIn('run-task', fake.calls)

    def test_a_trial_that_breaks_off_leaves_nothing(self):
        a, b, role_only = '1' * 32, '2' * 32, '3' * 32
        # Nothing printed, a crash after one name, and a program that does not exist.
        said = f'print(\'{{"attempt": "rolvya-attempt-{role_only}"}}\', flush=True); raise SystemExit(1)'
        for program, lost in (('', ()), (said, (role_only,))):
            with self.subTest(program):
                fake = FakeAws()
                fake.tasks['arn:task/x/trial'] = 'RUNNING'
                report = self.trial_with(fake, program, seed=lambda: self.sets(fake, a, b, lost=lost))
                self.assertFalse(report['passed'])
                self.assertEqual((fake.roles, fake.secrets, fake.definitions, fake.policies, fake.stack),
                                 ({}, {}, {}, {}, None))
                self.assertEqual(fake.tasks['arn:task/x/trial'], 'STOPPED')

    def test_a_refused_or_failed_trial_does_not_pass(self):
        for passed, code in ((False, 0), (True, 1)):
            result = json.dumps({'passed': passed, 'launches': 1})
            report = self.trial_with(FakeAws(), f'print({result!r}); raise SystemExit({code})')
            self.assertFalse(report['passed'])
        with self.assertRaises(qualify.Failed):
            self.trial_with(FakeAws(), '', approved=1.0)

    def test_a_trial_has_no_probe_and_no_dangling_reference(self):
        test = qualify.Qualification(FakeAws())
        whole = json.loads(test.template())
        test.trial_program = True
        template = json.loads(test.template())
        self.assertEqual(set(whole['Resources']) - set(template['Resources']), qualify.PROBE_ONLY)
        kept = set(template['Resources']) | set(template['Parameters'])

        def references(value):
            if isinstance(value, dict):
                for key, inner in value.items():
                    if key == 'Ref':
                        yield inner
                    elif key == 'Fn::GetAtt':
                        yield inner[0]
                    elif key == 'DependsOn':
                        yield from listed(inner)
                    else:
                        yield from references(inner)
            elif isinstance(value, list):
                for inner in value:
                    yield from references(inner)
        self.assertEqual({r for r in references(template) if not r.startswith('AWS::')} - kept, set())
        endpoints = [r for r in template['Resources'].values() if r['Type'] == 'AWS::EC2::VPCEndpoint']
        self.assertEqual(sum(e['Properties']['VpcEndpointType'] == 'Interface' for e in endpoints),
                         qualify.TRIAL_ENDPOINTS)
        self.assertNotIn('AWS::SecretsManager::Secret', {r['Type'] for r in template['Resources'].values()})
        self.assertLessEqual(qualify.estimate(True), 2.5)

    def test_launches_are_limited(self):
        test = qualify.Qualification(FakeAws(), say=lambda text: None)
        test.controller = {'AWS_ACCESS_KEY_ID': 'ControllerRole'}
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
