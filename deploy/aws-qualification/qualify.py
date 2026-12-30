#!/usr/bin/env python3
"""PROD-05: runs the Fargate isolation test in one AWS account and deletes everything again.

An operator tool for the Owner's computer, not a part of Rolvya. It needs Docker and the
AWS CLI, signed in to an account that is used for nothing else. It costs money, so `run`
needs the account number and the approved amount. See docs/operations/aws-qualification.md.
"""
import argparse
import datetime
import json
import os
import pathlib
import re
import subprocess
import sys
import time
import uuid

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
REGION = 'eu-central-1'
STACK = 'rolvya-qualification'
MAX_APPROVAL_USD = 5.0
MAX_LAUNCHES = 8
MAX_PARALLEL = 2
STACK_HOURS = 3  # no task can start and no secret can be read after this time
TASK_SECONDS = 900  # the probe ends by itself after 600 seconds; the rest is start and stop
# https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws, read on 2026-12-29, without tax
USD = {'vcpu_hour': 0.04656, 'gib_hour': 0.00511, 'endpoint_hour': 0.012, 'secret_month': 0.40,
       'image_gib_month': 0.10, 'log_gib': 0.63}
TASK_HOUR = USD['vcpu_hour'] + 2 * USD['gib_hour']
ENDPOINTS, SECRETS = 4, 3
FINDINGS = 14  # a probe that skips a check must not pass
FORBIDDEN_FOR_TASKS = ['ecs:RunTask', 'iam:PassRole', 'iam:CreateUser', 'iam:AttachRolePolicy', 'sts:AssumeRole',
                       's3:ListAllMyBuckets', 's3:PutObject', 'ec2:RunInstances', 'secretsmanager:PutSecretValue',
                       'secretsmanager:ListSecrets', 'ecr:PutImage', 'lambda:InvokeFunction']
FORBIDDEN_FOR_CONTROLLER = ['iam:CreateRole', 'iam:AttachRolePolicy', 'iam:PutRolePolicy', 'ecs:RegisterTaskDefinition',
                            'ecr:PutImage', 'ec2:AuthorizeSecurityGroupEgress', 'secretsmanager:GetSecretValue',
                            'cloudformation:UpdateStack', 's3:PutObject']


class Failed(Exception):
    """The test cannot continue. The text names no account and no secret."""


def estimate():
    """An upper estimate for one run. AWS does not enforce it."""
    return round(MAX_LAUNCHES * TASK_SECONDS / 3600 * TASK_HOUR + ENDPOINTS * STACK_HOURS * USD['endpoint_hour']
                 + SECRETS * USD['secret_month'] + USD['image_gib_month'] + 0.1 * USD['log_gib'], 2)


def aws(*arguments, credentials=None, stdin=None):
    """One AWS CLI call. Returns its JSON answer; a failure carries only AWS's error name."""
    environment = {k: v for k, v in os.environ.items() if credentials is None or not k.startswith('AWS_')}
    environment.update(credentials or {}, AWS_PAGER='', AWS_MAX_ATTEMPTS='3')
    done = subprocess.run(['aws', '--region', REGION, '--output', 'json', *arguments], input=stdin,
                          capture_output=True, text=True, env=environment, timeout=1800)
    if done.returncode:
        text = done.stderr
        name = text.split('(', 1)[1].split(')', 1)[0] if 'An error occurred (' in text else 'AWS CLI failed'
        raise Refused(name, text)
    return json.loads(done.stdout) if done.stdout.strip() else {}


class Refused(Exception):
    def __init__(self, name, text=''):
        super().__init__(name)
        self.name, self.text = name, text


class Qualification:
    def __init__(self, call=aws, clock=time.time, sleep=time.sleep, say=lambda text: print(text, flush=True)):
        self.call, self.clock, self.sleep, self.say = call, clock, sleep, say
        self.launches = 0
        self.running = set()
        self.results = []
        self.outputs = {}
        self.controller = None
        self.digest = None
        # ECS remembers a token after the stack is gone, so every run needs its own.
        self.token = uuid.uuid4().hex[:16]
        self.tokens = set()

    # ---- account and stack

    def check_account(self, account):
        found = self.call('sts', 'get-caller-identity')
        if found['Account'] != account:
            raise Failed('the AWS CLI is signed in to another account')
        if found['Arn'].endswith(':root'):
            raise Failed('sign in as the limited user of the test, not as the root user')

    def check_separation(self):
        """The account also holds other systems. A sign-in that can see its servers is too powerful."""
        try:
            self.call('lightsail', 'get-instances')
        except Refused as error:
            if error.name in ('AccessDenied', 'AccessDeniedException'):
                return
            raise
        raise Failed('this sign-in can see other servers of the account; use the limited user of the test')

    def stack(self):
        try:
            return self.call('cloudformation', 'describe-stacks', '--stack-name', STACK)['Stacks'][0]
        except Refused as error:
            if error.name == 'ValidationError' and 'does not exist' in error.text:
                return None
            raise

    def deploy(self, digest, expires):
        prefix = self.call('ec2', 'describe-managed-prefix-lists', '--filters',
                           f'Name=prefix-list-name,Values=com.amazonaws.{REGION}.s3')['PrefixLists']
        if len(prefix) != 1:
            raise Failed('the S3 prefix list of the region is not unique')
        action, waiter = ('update-stack', 'stack-update-complete') if digest else ('create-stack', 'stack-create-complete')
        self.call('cloudformation', action, '--stack-name', STACK, '--template-body', f'file://{HERE}/template.json',
                  '--capabilities', 'CAPABILITY_IAM', '--tags', 'Key=rolvya,Value=qualification', '--parameters',
                  f'ParameterKey=ImageDigest,ParameterValue={digest}', f'ParameterKey=ExpiresAt,ParameterValue={expires}',
                  f"ParameterKey=StoragePrefixList,ParameterValue={prefix[0]['PrefixListId']}")
        self.call('cloudformation', 'wait', waiter, '--stack-name', STACK)
        self.outputs = {o['OutputKey']: o['OutputValue'] for o in self.stack()['Outputs']}

    def delete(self):
        """Stops every task and deletes the stack. Safe to repeat."""
        try:
            for status in ('RUNNING', 'PENDING'):
                for task in self.call('ecs', 'list-tasks', '--cluster', STACK, '--desired-status', status)['taskArns']:
                    self.call('ecs', 'stop-task', '--cluster', STACK, '--task', task, '--reason', 'cleanup')
        except Refused as error:
            if error.name not in ('ClusterNotFoundException', 'InvalidParameterException'):
                self.say(f'stopping tasks: {error.name}')
        if self.stack():
            self.call('cloudformation', 'delete-stack', '--stack-name', STACK)
            self.call('cloudformation', 'wait', 'stack-delete-complete', '--stack-name', STACK)

    def leftovers(self):
        """What could still cost money, asked from each service and not from CloudFormation."""
        tagged = ['Name=tag:rolvya,Values=qualification']
        left = {
            'stack': [STACK] if self.stack() else [],
            'networks': self.call('ec2', 'describe-vpcs', '--filters', *tagged)['Vpcs'],
            'endpoints': [e for e in self.call('ec2', 'describe-vpc-endpoints')['VpcEndpoints'] if e['State'] != 'deleted'],
            'clusters': [c for c in self.call('ecs', 'list-clusters')['clusterArns'] if c.endswith('/' + STACK)],
            'images': [r for r in self.call('ecr', 'describe-repositories')['repositories']
                       if r['repositoryName'].startswith(STACK)],
            'secrets': self.call('secretsmanager', 'list-secrets', '--filters', 'Key=tag-key,Values=rolvya')['SecretList'],
        }
        return {name: len(found) for name, found in left.items() if found}

    # ---- tests

    def record(self, name, passed, **facts):
        self.results.append({'test': name, 'passed': bool(passed), **facts})
        self.say(f"{'ok  ' if passed else 'FAIL'} {name} {json.dumps(facts) if facts else ''}".rstrip())

    def assume_controller(self):
        for attempt in range(6):  # a new role needs some seconds until it can be used
            try:
                c = self.call('sts', 'assume-role', '--role-arn', self.outputs['ControllerRole'],
                              '--role-session-name', 'qualification')['Credentials']
                break
            except Refused:
                if attempt == 5:
                    raise
                self.sleep(10)
        self.controller = {'AWS_ACCESS_KEY_ID': c['AccessKeyId'], 'AWS_SECRET_ACCESS_KEY': c['SecretAccessKey'],
                           'AWS_SESSION_TOKEN': c['SessionToken']}

    def launch(self, definition, token, *extra):
        repeated = token in self.tokens
        if not repeated:
            if self.launches >= MAX_LAUNCHES or len(self.running) >= MAX_PARALLEL:
                raise Failed('the limit of launches is reached')
            self.launches += 1
            self.tokens.add(token)
        network = (f"awsvpcConfiguration={{subnets=[{self.outputs['Subnet']}],"
                   f"securityGroups=[{self.outputs['TaskGroup']}],assignPublicIp=DISABLED}}")
        answer = self.call('ecs', 'run-task', '--cluster', self.outputs['Cluster'], '--task-definition',
                           self.outputs[definition], '--count', '1', '--launch-type', 'FARGATE', '--platform-version',
                           '1.4.0', '--network-configuration', network, '--client-token', token, *extra,
                           credentials=self.controller)
        if answer.get('failures') or len(answer['tasks']) != 1:
            raise Failed('AWS did not start exactly one task')
        task = answer['tasks'][0]['taskArn']
        self.running.add(task)
        return task

    def wait(self, task, status, limit=TASK_SECONDS):
        start = self.clock()
        while True:
            found = self.call('ecs', 'describe-tasks', '--cluster', self.outputs['Cluster'], '--tasks', task,
                              credentials=self.controller)['tasks']
            if found and found[0]['lastStatus'] in (status, 'STOPPED'):
                if found[0]['lastStatus'] == 'STOPPED':
                    self.running.discard(task)
                return found[0]
            if self.clock() - start > limit:
                raise Failed(f'a task did not reach {status} in time')
            self.sleep(3)

    def log(self, definition, task):
        stream = f"{definition}/probe/{task.rsplit('/', 1)[1]}"
        events = []
        for _ in range(5):  # the last lines arrive some seconds after the task ended
            try:
                events = self.call('logs', 'get-log-events', '--log-group-name', '/rolvya/qualification',
                                   '--log-stream-name', stream, '--start-from-head')['events']
            except Refused:
                pass
            for event in events:
                line = json.loads(event['message'])
                if line.get('state') in ('finished', 'timeout'):
                    return line
            self.sleep(5)
        raise Failed('a task left no result')

    @staticmethod
    def must_have_started(task):
        if 'startedAt' not in task:
            reason = re.sub(r'[0-9]{12}', '<account>', task.get('stoppedReason', 'no reason given'))
            raise Failed(f'a task did not start: {reason[:600]}')

    def refused(self, name, expected, *arguments):
        """The controller role must not be able to do this."""
        try:
            answer = self.call(*arguments, credentials=self.controller)
        except Refused as error:
            self.record(name, error.name in expected, answer=error.name)
            return
        for task in answer.get('tasks', []):
            self.running.add(task['taskArn'])
        self.record(name, False, answer='allowed')

    @staticmethod
    def seconds(task, start, end):
        if start not in task or end not in task:
            return None
        parse = datetime.datetime.fromisoformat
        try:
            return round((parse(task[end]) - parse(task[start])).total_seconds(), 1)
        except (TypeError, ValueError):  # a measurement must not end the test
            return None

    def test(self):
        self.assume_controller()
        self.effective_permissions()
        # Two attempts at the same time, each trying to read the other's secret.
        pair = {name: self.launch(name, f'{self.token}-{name}') for name in ('CheckA', 'CheckB')}
        for name, task in pair.items():
            ended = self.wait(task, 'STOPPED')
            self.must_have_started(ended)
            line = self.log(name, task)
            wrong = [f for f in line.get('findings', []) if not f['contained']]
            container = ended['containers'][0]
            self.record(f'containment of {name}', line.get('contained') is True and len(line['findings']) == FINDINGS
                        and container.get('exitCode') == 0, findings=line.get('findings'), wrong=wrong)
            self.record(f'image of {name}', container.get('imageDigest') == self.digest,
                        seconds_to_start=self.seconds(ended, 'createdAt', 'startedAt'),
                        seconds_billed_about=self.seconds(ended, 'pullStartedAt', 'stoppedAt'))
        # The same token must never start a second task.
        first = self.launch('Hold', f'{self.token}-hold')
        again = self.launch('Hold', f'{self.token}-hold')
        self.record('repeated launch starts nothing new', first == again)
        held = self.wait(first, 'RUNNING')
        if held['lastStatus'] != 'RUNNING':
            self.must_have_started(held)
            raise Failed('the holding task ended early')
        asked = self.clock()
        self.call('ecs', 'stop-task', '--cluster', self.outputs['Cluster'], '--task', first, '--reason', 'test',
                  credentials=self.controller)
        ended = self.wait(first, 'STOPPED', 180)
        self.record('stop ends the task', ended.get('stopCode') == 'UserInitiated',
                    seconds=round(self.clock() - asked, 1),
                    seconds_billed_about=self.seconds(ended, 'pullStartedAt', 'stoppedAt'))
        self.controller_limits()

    def effective_permissions(self):
        """AWS's own policy evaluation, for actions that a task cannot even try without a route."""
        for role, forbidden in (('TaskRoleA', FORBIDDEN_FOR_TASKS), ('TaskRoleB', FORBIDDEN_FOR_TASKS),
                                ('ControllerRole', FORBIDDEN_FOR_CONTROLLER)):
            answer = self.call('iam', 'simulate-principal-policy', '--policy-source-arn', self.outputs[role],
                               '--action-names', *forbidden)['EvaluationResults']
            allowed = sorted(r['EvalActionName'] for r in answer if r['EvalDecision'] == 'allowed')
            self.record(f'permissions of {role}', len(answer) == len(forbidden) and not allowed, allowed=allowed)

    def controller_limits(self):
        denied = ('AccessDeniedException', 'AccessDenied')
        self.refused('controller cannot read a task secret', denied, 'secretsmanager', 'get-secret-value',
                     '--secret-id', self.outputs['SecretA'], '--query', 'ARN')
        network = f"awsvpcConfiguration={{subnets=[{self.outputs['Subnet']}],assignPublicIp=DISABLED}}"
        self.refused('controller cannot give a task its own role', denied, 'ecs', 'run-task', '--cluster',
                     self.outputs['Cluster'], '--task-definition', self.outputs['Hold'], '--launch-type', 'FARGATE',
                     '--network-configuration', network, '--overrides',
                     json.dumps({'taskRoleArn': self.outputs['ControllerRole']}))

    # ---- image

    def push(self, commit):
        registry = self.outputs['Registry']
        tag = f'{registry}:{commit[:12]}'
        source = subprocess.Popen(['git', 'archive', commit], cwd=ROOT, stdout=subprocess.PIPE)
        subprocess.run(['docker', 'build', '--platform', 'linux/amd64', '--provenance=false', '--sbom=false', '--tag', tag,
                        '--file', 'deploy/aws-qualification/Dockerfile', '-'], stdin=source.stdout, check=True)
        if source.wait():
            raise Failed('the commit could not be read')
        password = subprocess.run(['aws', '--region', REGION, 'ecr', 'get-login-password'], capture_output=True,
                                  text=True, check=True).stdout
        host = registry.split('/')[0]
        subprocess.run(['docker', 'login', '--username', 'AWS', '--password-stdin', host], input=password, text=True,
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            subprocess.run(['docker', 'push', '--quiet', tag], check=True, stdout=subprocess.DEVNULL)
        finally:
            subprocess.run(['docker', 'logout', host], stdout=subprocess.DEVNULL)
        self.digest = self.call('ecr', 'describe-images', '--repository-name', registry.split('/', 1)[1], '--image-ids',
                                f'imageTag={commit[:12]}')['imageDetails'][0]['imageDigest']

    # ---- whole run

    def run(self, account, approved, commit, push=None):
        if not estimate() <= approved <= MAX_APPROVAL_USD:
            raise Failed(f'the approved amount must be between {estimate()} and {MAX_APPROVAL_USD} USD')
        self.check_account(account)
        self.check_separation()
        if self.stack():
            raise Failed('an earlier test still exists; run `delete` first')
        start = self.clock()
        expires = time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime(start + STACK_HOURS * 3600))
        problem = None
        try:
            self.deploy('', expires)
            (push or self.push)(commit)
            self.deploy(self.digest, expires)
            self.test()
        except (Failed, Refused, subprocess.SubprocessError, KeyError, ValueError, KeyboardInterrupt) as error:
            problem = str(error) or type(error).__name__
            self.say(f'STOPPED: {type(error).__name__}: {problem}')
        finally:
            self.say('deleting everything')
            self.delete()
        left = self.leftovers()
        self.record('nothing is left', not left, left=left)
        hours = (self.clock() - start) / 3600
        return {'schema': 1, 'commit': commit, 'date': time.strftime('%Y-%m-%d', time.gmtime(start)),
                'passed': problem is None and all(r['passed'] for r in self.results), 'problem': problem,
                'launches': self.launches, 'hours': round(hours, 2), 'results': self.results,
                'estimated_usd_at_most': round(self.launches * TASK_SECONDS / 3600 * TASK_HOUR
                                               + ENDPOINTS * hours * USD['endpoint_hour'] + 0.05, 2)}


def cost(call, account, start, end):
    """What AWS charged between two days, without Lightsail. The question itself costs 0.01 USD."""
    found = call('sts', 'get-caller-identity')
    if found['Account'] != account:
        raise Failed('the AWS CLI is signed in to another account')
    days = call('ce', 'get-cost-and-usage', '--time-period', f'Start={start},End={end}', '--granularity', 'DAILY',
                '--metrics', 'UnblendedCost', '--filter',
                '{"Not":{"Dimensions":{"Key":"SERVICE","Values":["Amazon Lightsail"]}}}', '--group-by', 'Type=DIMENSION,Key=USAGE_TYPE')['ResultsByTime']
    total = {}
    for day in days:
        for group in day['Groups']:
            amount = float(group['Metrics']['UnblendedCost']['Amount'])
            total[group['Keys'][0]] = total.get(group['Keys'][0], 0) + amount
    return {'by_usage': {k: round(v, 6) for k, v in sorted(total.items()) if v}, 'usd': round(sum(total.values()), 4)}


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest='command', required=True)
    commands.add_parser('estimate', help='show the estimated cost; contacts nothing')
    for name, text in (('run', 'create, test and delete'), ('delete', 'delete everything that a test left'),
                       ('cost', 'read the actual charge, at the earliest one day later')):
        command = commands.add_parser(name, help=text)
        command.add_argument('--account', required=True, help='12-digit number of the account for this test')
        if name == 'run':
            command.add_argument('--approved-usd', type=float, required=True)
            command.add_argument('--report', type=pathlib.Path, required=True, help='new file for the result')
        if name == 'cost':
            command.add_argument('--start', required=True)
            command.add_argument('--end', required=True, help='the day after the last day')
    options = parser.parse_args()
    if options.command == 'estimate':
        print(json.dumps({'estimated_usd_at_most': estimate(), 'prices_read': '2026-12-29', 'enforced_by_aws': False}))
        return 0
    test = Qualification()
    if options.command == 'cost':
        print(json.dumps(cost(aws, options.account, options.start, options.end), indent=2))
        return 0
    if options.command == 'delete':
        test.check_account(options.account)
        test.delete()
        left = test.leftovers()
        print(json.dumps({'left': left}))
        return 1 if left else 0
    if options.report.exists():
        raise Failed('the report file exists already')
    git = ['git', '-C', str(ROOT)]
    if subprocess.run([*git, 'status', '--porcelain'], capture_output=True, text=True, check=True).stdout:
        raise Failed('commit or remove local changes first; the image is built from a commit')
    commit = subprocess.run([*git, 'rev-parse', 'HEAD'], capture_output=True, text=True, check=True).stdout.strip()
    report = test.run(options.account, options.approved_usd, commit)
    options.report.write_text(json.dumps(report, indent=2) + '\n')
    print(json.dumps({k: report[k] for k in ('passed', 'problem', 'launches', 'estimated_usd_at_most')}))
    return 0 if report['passed'] else 1


if __name__ == '__main__':
    try:
        sys.exit(main())
    except Failed as error:
        sys.exit(f'refused: {error}')
    except Refused as error:
        sys.exit(f'AWS answered: {error.name}. Run `delete` and check that nothing is left.')
