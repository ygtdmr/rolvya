#!/usr/bin/env python3
"""PROD-05: tests Fargate isolation, the path to one controller and the permissions for
workers in one AWS account, and deletes everything again. `trial` does the same around
the separate trial program of docs/operations/aws-worker-trial.md.

An operator tool for the Owner's computer, not a part of Rolvya. It needs Docker and the
AWS CLI, signed in to an account that is used for nothing else. It costs money, so `run`
needs the account number and the approved amount. See docs/operations/aws-qualification.md.
"""
import argparse
import datetime
import hashlib
import io
import ipaddress
import json
import os
import pathlib
import re
import subprocess
import sys
import tarfile
import threading
import time
import uuid

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent
REGION = 'eu-central-1'
STACK = 'rolvya-qualification'
CLUSTER = 'rolvya-workers'  # the name in deploy/aws-worker/controller-policy.json
TASK_SHAPE = json.loads((HERE / 'attempt.json').read_text())  # a Rust test compares it with the product
IMAGES = {'probe': 'deploy/aws-qualification/Dockerfile', 'coding': 'deploy/worker/Dockerfile',
          'verifier': 'deploy/verifier/Dockerfile'}
COMMANDS = {'coding': ['rolvya-coding-worker', '--provider-proxy'],
            'verifier': ['/opt/rolvya/verifier', '--policy', 'a' * 64, '--executables', 'b' * 64]}
# Only the test with the probe needs these. Without them a trial also costs less.
PROBE_ONLY = {'SecretA', 'SecretAPolicy', 'SecretB', 'SecretBPolicy', 'SecretExpired', 'SecretExpiredPolicy',
              'TaskRoleA', 'TaskRoleAPolicy', 'TaskRoleB', 'TaskRoleBPolicy', 'CheckA', 'CheckB', 'Hold',
              'ControllerRole', 'LogGroup', 'LogsEndpoint'}
MAX_APPROVAL_USD = 5.0
MAX_LAUNCHES = 8
MAX_PARALLEL = 2
STACK_HOURS = 3  # no task can start and no secret can be read after this time
TASK_SECONDS = 900  # the probe ends by itself after 600 seconds; the rest is start and stop
# https://pricing.us-east-1.amazonaws.com/offers/v1.0/aws, read on 2026-12-29, without tax
USD = {'vcpu_hour': 0.04656, 'gib_hour': 0.00511, 'endpoint_hour': 0.012, 'secret_month': 0.40,
       'image_gib_month': 0.10, 'log_gib': 0.63}
TASK_HOUR = USD['vcpu_hour'] + 2 * USD['gib_hour']
ENDPOINTS, SECRETS, ATTEMPTS = 4, 3, 2
TRIAL_LAUNCHES, TRIAL_ENDPOINTS, TRIAL_ATTEMPTS = 4, 3, 4
SESSION_SECONDS = 3300  # the trial program accepts at most one hour; the rest is for different clocks
FINDINGS = 16  # a probe that skips a check must not pass
FORBIDDEN_FOR_TASKS = ['ecs:RunTask', 'iam:PassRole', 'iam:CreateUser', 'iam:AttachRolePolicy', 'sts:AssumeRole',
                       's3:ListAllMyBuckets', 's3:PutObject', 'ec2:RunInstances', 'secretsmanager:PutSecretValue',
                       'secretsmanager:ListSecrets', 'ecr:PutImage', 'lambda:InvokeFunction']
FORBIDDEN_FOR_CONTROLLER = ['iam:CreateRole', 'iam:AttachRolePolicy', 'iam:PutRolePolicy', 'ecs:RegisterTaskDefinition',
                            'ecr:PutImage', 'ec2:AuthorizeSecurityGroupEgress', 'secretsmanager:GetSecretValue',
                            'cloudformation:UpdateStack', 's3:PutObject']
FORBIDDEN_FOR_WORKER_CONTROLLER = ['iam:AttachRolePolicy', 'iam:CreateUser', 'iam:PutRolePermissionsBoundary',
                                   'iam:DeleteRolePermissionsBoundary', 'iam:UpdateAssumeRolePolicy', 'ecr:PutImage',
                                   'ec2:AuthorizeSecurityGroupEgress', 'ec2:CreateRoute', 'ec2:RunInstances',
                                   'secretsmanager:GetSecretValue', 'cloudformation:UpdateStack',
                                   'lightsail:DeleteInstance', 's3:PutObject']
DENIED = ('AccessDeniedException', 'AccessDenied')
# AWS needs some seconds until every service knows a new role.
NOT_YET = ('NoSuchEntity', 'ClientException', 'MalformedPolicyDocumentException', 'InvalidParameterException',
           'ResourceNotFoundException')
MISSING = ('NoSuchEntity', 'ResourceNotFoundException')


class Failed(Exception):
    """The test cannot continue. The text names no account and no secret."""


def estimate(trial=False):
    """An upper estimate for one run. AWS does not enforce it."""
    launches, endpoints, secrets = (TRIAL_LAUNCHES, TRIAL_ENDPOINTS, TRIAL_ATTEMPTS) if trial else \
        (MAX_LAUNCHES, ENDPOINTS, SECRETS + ATTEMPTS)
    return round(launches * TASK_SECONDS / 3600 * TASK_HOUR + endpoints * STACK_HOURS * USD['endpoint_hour']
                 + secrets * USD['secret_month'] + USD['image_gib_month'] + 0.1 * USD['log_gib'], 2)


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


def controller_address(text):
    """`[2001:db8::1]:8444` in its shortest spelling, as address and port."""
    found = re.fullmatch(r'\[([0-9a-f:]+)\]:([0-9]{4,5})', text)
    try:
        address, port = ipaddress.IPv6Address(found[1]), int(found[2])
    except (TypeError, ValueError):
        raise Failed('the controller must be given as [IPv6 address]:port') from None
    if str(address) != found[1] or not 1024 <= port <= 65535 or address.is_loopback or address.is_link_local \
            or address.is_multicast or address.is_unspecified or address.ipv4_mapped:
        raise Failed('the controller must be given as [IPv6 address]:port, in the shortest spelling')
    return str(address), port


def filled(part, **values):
    """One part of attempt.json with its `${names}` replaced."""
    text = json.dumps(TASK_SHAPE[part])
    for name, value in values.items():
        text = text.replace(f'"${{{name}}}"', json.dumps(value))
        if isinstance(value, str):
            text = text.replace(f'${{{name}}}', value)
    if '${' in text:
        raise Failed('attempt.json has an unknown name')
    return json.loads(text)


class Attempt:
    """Fixed names, so that a later `delete` finds everything after a crash. The trial
    program chooses its own names; they are read from its output or found at AWS."""

    def __init__(self, purpose, tag=None):
        self.purpose = purpose
        self.tag = tag or hashlib.sha256(f'rolvya-qualification {purpose}'.encode()).hexdigest()
        self.role = self.family = f'rolvya-attempt-{self.tag[:32]}'
        self.secret = f'rolvya/attempt/{self.tag[:32]}'


class Qualification:
    def __init__(self, call=aws, clock=time.time, sleep=time.sleep, say=lambda text: print(text, flush=True)):
        self.call, self.clock, self.sleep, self.say = call, clock, sleep, say
        self.launches = 0
        self.running = set()
        self.results = []
        self.outputs = {}
        self.trial_program = False
        self.controller = None
        self.worker_controller = None
        self.address = self.port = self.certificate = None
        self.digests = {}
        self.attempts = [Attempt(purpose) for purpose in COMMANDS]
        self.waited = {}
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

    def template(self):
        """The template with the product's own policy for the controller, as one line."""
        template = json.loads((HERE / 'template.json').read_text())
        for policy in template['Resources']['WorkerControllerRole']['Properties']['Policies']:
            if 'Rolvya::File' in policy['PolicyDocument']:
                policy['PolicyDocument'] = json.loads((HERE.parent / policy['PolicyDocument']['Rolvya::File']).read_text())
        if self.trial_program:
            for part in ('Resources', 'Outputs'):
                template[part] = {k: v for k, v in template[part].items() if k not in PROBE_ONLY}
        return json.dumps(template, separators=(',', ':'))

    def deploy(self, digest, expires):
        prefix = self.call('ec2', 'describe-managed-prefix-lists', '--filters',
                           f'Name=prefix-list-name,Values=com.amazonaws.{REGION}.s3')['PrefixLists']
        if len(prefix) != 1:
            raise Failed('the S3 prefix list of the region is not unique')
        action, waiter = ('update-stack', 'stack-update-complete') if digest else ('create-stack', 'stack-create-complete')
        values = {'ImageDigest': digest, 'ExpiresAt': expires, 'StoragePrefixList': prefix[0]['PrefixListId']}
        if digest:
            values.update(ControllerAddress=self.address, ControllerPort=self.port, CertificateDigest=self.certificate)
        self.call('cloudformation', action, '--stack-name', STACK, '--template-body', self.template(),
                  '--capabilities', 'CAPABILITY_IAM', '--tags', 'Key=rolvya,Value=qualification', '--parameters',
                  *(f'ParameterKey={name},ParameterValue={value}' for name, value in values.items()))
        self.call('cloudformation', 'wait', waiter, '--stack-name', STACK)
        self.outputs = self.outputs_of(self.stack())

    @staticmethod
    def outputs_of(stack):
        return {o['OutputKey']: o['OutputValue'] for o in stack.get('Outputs', [])}

    def delete(self):
        """Stops every task and deletes the stack. Safe to repeat."""
        stack = self.stack()
        # Without this stack, a cluster of the same name belongs to somebody else.
        if stack and 'Cluster' in self.outputs_of(stack):
            try:
                for status in ('RUNNING', 'PENDING'):
                    for task in self.call('ecs', 'list-tasks', '--cluster', CLUSTER, '--desired-status', status)['taskArns']:
                        self.call('ecs', 'stop-task', '--cluster', CLUSTER, '--task', task, '--reason', 'cleanup')
            except Refused as error:
                if error.name not in ('ClusterNotFoundException', 'InvalidParameterException'):
                    self.say(f'stopping tasks: {error.name}')
            self.find_attempts()
        for attempt in self.attempts:
            try:
                self.remove(attempt)
            except Refused as error:  # the stack must go in any case; `leftovers` names what stays
                self.say(f'removing the {attempt.purpose} attempt: {error.name}')
        if stack:
            self.call('cloudformation', 'delete-stack', '--stack-name', STACK)
            self.call('cloudformation', 'wait', 'stack-delete-complete', '--stack-name', STACK)

    def note_attempt(self, name):
        found = re.fullmatch('rolvya[-/]attempt[-/]([0-9a-f]{32})', name)
        if found and all(a.tag[:32] != found[1] for a in self.attempts):
            self.attempts.append(Attempt('trial', found[1]))

    def find_attempts(self):
        """Sets of the trial program, also when its output is lost. Only called while the
        stack of this tool owns the worker cluster, so no other controller can own them."""
        try:
            for name in self.call('ecs', 'list-task-definition-families', '--family-prefix', 'rolvya-attempt-',
                                  '--status', 'ALL')['families']:
                self.note_attempt(name)
            for secret in self.call('secretsmanager', 'list-secrets', '--filters',
                                    'Key=name,Values=rolvya/attempt/')['SecretList']:
                self.note_attempt(secret['Name'])
        except Refused as error:
            self.say(f'looking for sets of the trial: {error.name}')

    def remove(self, attempt, credentials=None):
        """In the product's order: definition, secret, role. What is missing is skipped."""
        def gone(*arguments):
            try:
                return self.call(*arguments, credentials=credentials)
            except Refused as error:
                if error.name not in MISSING:
                    raise
                return {}
        for status in ('ACTIVE', 'INACTIVE'):
            found = self.call('ecs', 'list-task-definitions', '--family-prefix', attempt.family, '--status', status,
                              credentials=credentials)['taskDefinitionArns']
            for definition in found if status == 'ACTIVE' else []:
                self.call('ecs', 'deregister-task-definition', '--task-definition', definition, credentials=credentials)
            if found and status == 'INACTIVE':
                self.call('ecs', 'delete-task-definitions', '--task-definitions', *found, credentials=credentials)
        gone('secretsmanager', 'delete-secret', '--secret-id', attempt.secret, '--force-delete-without-recovery')
        gone('iam', 'delete-role-policy', '--role-name', attempt.role, '--policy-name', 'read-own-secret')
        gone('iam', 'delete-role', '--role-name', attempt.role)

    def exists(self, *arguments):
        try:
            return [self.call(*arguments)]
        except Refused as error:
            if error.name in MISSING:
                return []
            raise

    def leftovers(self):
        """What could still cost money, asked from each service and not from CloudFormation."""
        tagged = ['Name=tag:rolvya,Values=qualification']
        left = {
            'stack': [STACK] if self.stack() else [],
            'networks': self.call('ec2', 'describe-vpcs', '--filters', *tagged)['Vpcs'],
            'endpoints': [e for e in self.call('ec2', 'describe-vpc-endpoints')['VpcEndpoints'] if e['State'] != 'deleted'],
            'ways out': self.call('ec2', 'describe-egress-only-internet-gateways', '--filters',
                                  *tagged)['EgressOnlyInternetGateways'],
            'clusters': self.clusters(),
            'attempt roles': [r for a in self.attempts for r in self.exists('iam', 'get-role', '--role-name', a.role)],
            'attempt definitions': [d for a in self.attempts for d in self.call(
                'ecs', 'list-task-definitions', '--family-prefix', a.family, '--status', 'ACTIVE')['taskDefinitionArns']],
            'images': [r for r in self.call('ecr', 'describe-repositories')['repositories']
                       if r['repositoryName'].startswith(STACK)],
            'secrets': self.call('secretsmanager', 'list-secrets', '--filters', 'Key=tag-key,Values=rolvya')['SecretList'],
        }
        return {name: len(found) for name, found in left.items() if found}

    def clusters(self):
        return [c for c in self.call('ecs', 'list-clusters')['clusterArns'] if c.endswith('/' + CLUSTER)]

    def network(self):
        """The IPv6 range that AWS gave to the test network."""
        networks = self.call('ec2', 'describe-vpcs', '--vpc-ids', self.outputs['Vpc'])['Vpcs']
        ranges = [a['Ipv6CidrBlock'] for v in networks for a in v.get('Ipv6CidrBlockAssociationSet', [])
                  if a['Ipv6CidrBlockState']['State'] == 'associated']
        if len(ranges) != 1:
            raise Failed('the test network has no single IPv6 range')
        return str(ipaddress.IPv6Network(ranges[0]))

    # ---- tests

    def record(self, name, passed, **facts):
        self.results.append({'test': name, 'passed': bool(passed), **facts})
        self.say(f"{'ok  ' if passed else 'FAIL'} {name} {json.dumps(facts) if facts else ''}".rstrip())

    def session(self, role, *extra):
        for attempt in range(6):  # a new role needs some seconds until it can be used
            try:
                return self.call('sts', 'assume-role', '--role-arn', self.outputs[role],
                                 '--role-session-name', 'qualification', *extra)['Credentials']
            except Refused:
                if attempt == 5:
                    raise
                self.sleep(10)

    def assume(self, role):
        c = self.session(role)
        return {'AWS_ACCESS_KEY_ID': c['AccessKeyId'], 'AWS_SECRET_ACCESS_KEY': c['SecretAccessKey'],
                'AWS_SESSION_TOKEN': c['SessionToken']}

    def launch(self, definition, token, *extra, credentials=None):
        repeated = token in self.tokens
        if not repeated:
            if self.launches >= MAX_LAUNCHES or len(self.running) >= MAX_PARALLEL:
                raise Failed('the limit of launches is reached')
            self.launches += 1
            self.tokens.add(token)
        network = (f"awsvpcConfiguration={{subnets=[{self.outputs['Subnet']}],"
                   f"securityGroups=[{self.outputs['TaskGroup']}],assignPublicIp=DISABLED}}")
        answer = self.call('ecs', 'run-task', '--cluster', self.outputs['Cluster'], '--task-definition',
                           self.outputs.get(definition, definition), '--count', '1', '--launch-type', 'FARGATE',
                           '--platform-version', '1.4.0', '--network-configuration', network, '--client-token', token, *extra,
                           credentials=credentials or self.controller)
        if answer.get('failures') or len(answer['tasks']) != 1:
            raise Failed('AWS did not start exactly one task')
        task = answer['tasks'][0]['taskArn']
        self.running.add(task)
        return task

    def wait(self, task, status, limit=TASK_SECONDS, credentials=None):
        start = self.clock()
        while True:
            found = self.call('ecs', 'describe-tasks', '--cluster', self.outputs['Cluster'], '--tasks', task,
                              credentials=credentials or self.controller)['tasks']
            if found and found[0]['lastStatus'] in (status, 'STOPPED'):
                if found[0]['lastStatus'] == 'STOPPED':
                    self.running.discard(task)
                return found[0]
            if self.clock() - start > limit:
                raise Failed(f'a task did not reach {status} in time')
            self.sleep(3)

    def log(self, definition, task, container='probe', states=('finished', 'timeout')):
        stream = f"{definition}/{container}/{task.rsplit('/', 1)[1]}"
        events = []
        for _ in range(5):  # the last lines arrive some seconds after the task ended
            try:
                events = self.call('logs', 'get-log-events', '--log-group-name', '/rolvya/qualification',
                                   '--log-stream-name', stream, '--start-from-head')['events']
            except Refused:
                pass
            for event in events:
                line = json.loads(event['message'])
                if line.get('state') in states:
                    return line
            self.sleep(5)
        raise Failed('a task left no result')

    @staticmethod
    def must_have_started(task):
        if 'startedAt' not in task:
            reason = re.sub(r'[0-9]{12}', '<account>', task.get('stoppedReason', 'no reason given'))
            raise Failed(f'a task did not start: {reason[:600]}')

    def refused(self, name, expected, *arguments, credentials=None):
        """The controller role must not be able to do this."""
        try:
            answer = self.call(*arguments, credentials=credentials or self.controller)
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
        self.controller = self.assume('ControllerRole')
        self.worker_controller = self.assume('WorkerControllerRole')
        self.effective_permissions(('TaskRoleA', FORBIDDEN_FOR_TASKS), ('TaskRoleB', FORBIDDEN_FOR_TASKS),
                                   ('ControllerRole', FORBIDDEN_FOR_CONTROLLER),
                                   ('WorkerControllerRole', FORBIDDEN_FOR_WORKER_CONTROLLER))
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
            self.record(f'image of {name}', container.get('imageDigest') == self.digests['probe'],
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
        self.product()

    # ---- the real programs, with the permissions and resources of the product

    def ask(self, *arguments):
        """A call that the controller of the product makes, with its own policy."""
        name = f'{arguments[0]} {arguments[1]}'
        for attempt in range(8):
            try:
                return self.call(*arguments, credentials=self.worker_controller)
            except Refused as error:
                if error.name not in NOT_YET or attempt == 7:
                    raise Failed(f'the controller could not {name}: {error.name}') from None
                self.waited[name] = self.waited.get(name, 0) + 5
                self.sleep(5)

    def create(self, attempt, account, until):
        """The calls of the product, in its order. Every answer is compared as there."""
        limit = f'arn:aws:iam::{account}:policy/rolvya-attempt-boundary'
        role = f'arn:aws:iam::{account}:role/rolvya/attempt/{attempt.role}'
        trust = filled('trust', account=account)
        # Allowed by the limit of this test, so a refusal comes from the product's policy.
        self.refused(f'no {attempt.purpose} role with another limit', DENIED, 'iam', 'create-role', '--path',
                     '/rolvya/attempt/', '--role-name', attempt.role, '--assume-role-policy-document', json.dumps(trust),
                     '--permissions-boundary', f'arn:aws:iam::{account}:policy/rolvya-test-boundary',
                     credentials=self.worker_controller)
        self.ask('iam', 'create-role', '--path', '/rolvya/attempt/', '--role-name', attempt.role,
                 '--assume-role-policy-document', json.dumps(trust), '--permissions-boundary', limit,
                 '--max-session-duration', '3600', '--tags', f'Key=rolvya-attempt,Value={attempt.tag}')
        made = self.ask('iam', 'get-role', '--role-name', attempt.role)['Role']
        attached = self.ask('iam', 'list-attached-role-policies', '--role-name', attempt.role)['AttachedPolicies']
        right = (made['Arn'] == role and made['PermissionsBoundary']['PermissionsBoundaryArn'] == limit
                 and made['AssumeRolePolicyDocument'] == trust and not attached)
        self.ask('secretsmanager', 'create-secret', '--name', attempt.secret, '--tags',
                 f'Key=rolvya-attempt,Value={attempt.tag}')
        found = self.ask('secretsmanager', 'describe-secret', '--secret-id', attempt.secret)
        secret = found['ARN']
        right = right and not found.get('VersionIdsToStages')
        policy = filled('role_policy', secret=secret)
        self.ask('iam', 'put-role-policy', '--role-name', attempt.role, '--policy-name', 'read-own-secret',
                 '--policy-document', json.dumps(policy))
        names = self.ask('iam', 'list-role-policies', '--role-name', attempt.role)['PolicyNames']
        read = self.ask('iam', 'get-role-policy', '--role-name', attempt.role, '--policy-name', 'read-own-secret')
        right = right and names == ['read-own-secret'] and read['PolicyDocument'] == policy
        definition = filled('definition', family=attempt.family, role=role, execution_role=self.outputs['ExecutionRole'],
                            container=attempt.purpose, secret=secret, command=COMMANDS[attempt.purpose],
                            image=f"{self.outputs['Registry']}@{self.digests[attempt.purpose]}",
                            controller=f'https://[{self.address}]:{self.port}/', work=f'{attempt.purpose}-work',
                            tag=attempt.tag)
        # The one difference to the product: without a log, a stop has no visible reason.
        definition['containerDefinitions'][0]['logConfiguration'] = {'logDriver': 'awslogs', 'options': {
            'awslogs-group': '/rolvya/qualification', 'awslogs-region': REGION, 'awslogs-stream-prefix': attempt.purpose}}
        arn = self.ask('ecs', 'register-task-definition', '--cli-input-json',
                       json.dumps(definition))['taskDefinition']['taskDefinitionArn']
        back = self.ask('ecs', 'describe-task-definition', '--task-definition', arn, '--include', 'TAGS')
        shown = back['taskDefinition']['containerDefinitions'][0]
        right = right and shown['dockerLabels'] == definition['containerDefinitions'][0]['dockerLabels'] \
            and back['tags'] == definition['tags']
        self.record(f'the product can create the {attempt.purpose} set', right)
        protect = json.dumps(filled('secret_policy', secret=secret, role=role, until=until))
        checked = self.ask('secretsmanager', 'validate-resource-policy', '--secret-id', secret, '--resource-policy', protect)
        self.ask('secretsmanager', 'put-resource-policy', '--secret-id', secret, '--resource-policy', protect,
                 '--block-public-policy')
        actual = self.ask('secretsmanager', 'get-resource-policy', '--secret-id', secret)['ResourcePolicy']
        self.ask('secretsmanager', 'put-secret-value', '--secret-id', secret, '--client-request-token', uuid.uuid4().hex,
                 '--secret-string', 'worthless-value-of-the-test')
        self.record(f'the {attempt.purpose} secret has one reader',
                    checked['PolicyValidationPassed'] and json.loads(actual) == json.loads(protect))
        self.refused(f'the product cannot read the {attempt.purpose} secret', DENIED, 'secretsmanager', 'get-secret-value',
                     '--secret-id', secret, '--query', 'ARN', credentials=self.worker_controller)
        self.outputs[f'role of {attempt.purpose}'] = role
        self.effective_permissions((f'role of {attempt.purpose}', FORBIDDEN_FOR_TASKS))
        return arn

    def product(self):
        """The programs find their labels and their secret, and stop at its worthless content.
        A verifier that cannot confine commands stops earlier, with `Unconfined`."""
        account = self.outputs['ExecutionRole'].split(':')[4]
        until = time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime(self.clock() + 1800))
        definitions = {a.purpose: self.create(a, account, until) for a in self.attempts}
        tasks = {}
        for purpose, definition in definitions.items():
            for attempt in range(8):
                try:
                    tasks[purpose] = self.launch(definition, f'{self.token}-{purpose}', credentials=self.worker_controller)
                    break
                except Refused as error:
                    if error.name not in NOT_YET or attempt == 7:
                        raise Failed(f'the controller could not start the {purpose} task: {error.name}') from None
                    self.waited['ecs run-task'] = self.waited.get('ecs run-task', 0) + 5
                    self.sleep(5)
        for purpose, task in tasks.items():
            ended = self.wait(task, 'STOPPED', credentials=self.worker_controller)
            self.must_have_started(ended)
            line = self.log(purpose, task, purpose, ('stopped', 'failed', 'submitted'))
            container = ended['containers'][0]
            self.record(f'the {purpose} program reads its labels and secret',
                        line['event'] == f"coding_{'worker' if purpose == 'coding' else purpose}"
                        and line['reason'] == 'Bootstrap(Integrity)' and container.get('exitCode') == 66
                        and container.get('imageDigest') == self.digests[purpose], reason=line['reason'],
                        seconds_to_start=self.seconds(ended, 'createdAt', 'startedAt'))
        try:
            for attempt in self.attempts:
                self.remove(attempt, self.worker_controller)
            left = [a.purpose for a in self.attempts if self.exists('iam', 'get-role', '--role-name', a.role)]
            self.record('the product can remove its sets', not left, left=left)
        except Refused as error:
            self.record('the product can remove its sets', False, answer=error.name)
        # The product has to wait as long before it may launch.
        self.record('waiting for new roles', True, seconds=self.waited)

    def effective_permissions(self, *roles):
        """AWS's own policy evaluation, for actions that a task cannot even try without a route."""
        for role, forbidden in roles:
            answer = self.call('iam', 'simulate-principal-policy', '--policy-source-arn', self.outputs[role],
                               '--action-names', *forbidden)['EvaluationResults']
            allowed = sorted(r['EvalActionName'] for r in answer if r['EvalDecision'] == 'allowed')
            self.record(f'permissions of {role}', len(answer) == len(forbidden) and not allowed, allowed=allowed)

    def controller_limits(self):
        self.refused('controller cannot read a task secret', DENIED, 'secretsmanager', 'get-secret-value',
                     '--secret-id', self.outputs['SecretA'], '--query', 'ARN')
        network = f"awsvpcConfiguration={{subnets=[{self.outputs['Subnet']}],assignPublicIp=DISABLED}}"
        self.refused('controller cannot give a task its own role', DENIED, 'ecs', 'run-task', '--cluster',
                     self.outputs['Cluster'], '--task-definition', self.outputs['Hold'], '--launch-type', 'FARGATE',
                     '--network-configuration', network, '--overrides',
                     json.dumps({'taskRoleArn': self.outputs['ControllerRole']}))

    # ---- image

    def push(self, commit):
        registry = self.outputs['Registry']
        images = {name: file for name, file in IMAGES.items() if not self.trial_program or name != 'probe'}
        tags = {name: f'{registry}:{name}-{commit[:12]}' for name in images}
        for name, file in images.items():
            source = subprocess.Popen(['git', 'archive', commit], cwd=ROOT, stdout=subprocess.PIPE)
            subprocess.run(['docker', 'build', '--platform', 'linux/amd64', '--provenance=false', '--sbom=false', '--tag',
                            tags[name], '--file', file, '-'], stdin=source.stdout, check=True)
            if source.wait():
                raise Failed('the commit could not be read')
        password = subprocess.run(['aws', '--region', REGION, 'ecr', 'get-login-password'], capture_output=True,
                                  text=True, check=True).stdout
        host = registry.split('/')[0]
        subprocess.run(['docker', 'login', '--username', 'AWS', '--password-stdin', host], input=password, text=True,
                       check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            for tag in tags.values():
                subprocess.run(['docker', 'push', '--quiet', tag], check=True, stdout=subprocess.DEVNULL)
        finally:
            subprocess.run(['docker', 'logout', host], stdout=subprocess.DEVNULL)
        for name, tag in tags.items():
            found = self.call('ecr', 'describe-images', '--repository-name', registry.split('/', 1)[1], '--image-ids',
                              f"imageTag={tag.rsplit(':', 1)[1]}")
            self.digests[name] = found['imageDetails'][0]['imageDigest']
        if self.trial_program:
            self.shell = self.digest_in(tags['verifier'], '/usr/bin/dash')

    @staticmethod
    def digest_in(image, path):
        """SHA-256 of one file of an image, without running anything of it."""
        docker = lambda *a: subprocess.run(['docker', *a], check=True, capture_output=True).stdout
        container = docker('create', '--platform', 'linux/amd64', image).decode().strip()
        try:
            with tarfile.open(fileobj=io.BytesIO(docker('cp', f'{container}:{path}', '-'))) as archive:
                (file,) = archive.getmembers()
                if not file.isfile():
                    raise Failed('the shell of the verifier image is not a file')
                return hashlib.sha256(archive.extractfile(file).read()).hexdigest()
        finally:
            docker('rm', container)

    # ---- whole run

    def prepare(self, account):
        """Creates what costs nothing, so that the controller's host can be opened for its range."""
        self.check_account(account)
        self.check_separation()
        if self.stack():
            raise Failed('an earlier test still exists; run `delete` first')
        if self.clusters():
            raise Failed(f'the account already has a cluster {CLUSTER}; this test would disturb it')
        setting = self.call('ecs', 'list-account-settings', '--name', 'dualStackIPv6', '--effective-settings')['settings']
        if [v['value'] for v in setting] != ['enabled']:
            raise Failed('the account does not give tasks an IPv6 address; its administrator must enable dualStackIPv6 for ECS')
        if not self.exists('iam', 'get-policy', '--policy-arn', f'arn:aws:iam::{account}:policy/rolvya-attempt-boundary'):
            raise Failed('the policy rolvya-attempt-boundary is missing; create it from deploy/aws-worker')
        self.deploy('', time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime(self.clock())))
        return self.network()

    def run(self, account, approved, commit, controller, certificate, push=None):
        if not re.fullmatch('[0-9a-f]{64}', certificate):
            raise Failed('the certificate digest must have 64 hexadecimal digits')
        self.certificate = certificate
        return self.whole(account, approved, commit, controller, self.test, push)

    def trial(self, account, approved, commit, controller, program, push=None):
        """Everything around the trial program, which makes its own certificate."""
        self.trial_program, self.certificate = True, ''
        return self.whole(account, approved, commit, controller, lambda: self.start_trial(account, program), push)

    def start_trial(self, account, program):
        """The program gets a short session of the controller's role, over standard input only."""
        role = self.outputs['WorkerControllerRole']
        known = self.call('iam', 'get-role', '--role-name', role.rsplit('/', 1)[-1])['Role']
        start = lambda name, output: {'image': f"{self.outputs['Registry']}@{self.digests[name]}",
                                      'execution_role': self.outputs[output]}
        settings = {'cluster': self.outputs['Cluster'], 'vpc': self.outputs['Vpc'], 'subnet': self.outputs['Subnet'],
                    'security_group': self.outputs['TaskGroup'], 'controller_role': role,
                    'controller_role_id': known['RoleId'],
                    'boundary': f'arn:aws:iam::{account}:policy/rolvya-attempt-boundary',
                    'worker': start('coding', 'ExecutionRole'), 'verifier': start('verifier', 'VerifierExecutionRole'),
                    'shell_sha256': self.shell, 'address': self.address, 'port': self.port, 'workers': self.network()}
        credentials = self.session('WorkerControllerRole', '--duration-seconds', str(SESSION_SECONDS))
        given = json.dumps({'settings': settings, 'session': {'Credentials': credentials}})
        result = None
        child = subprocess.Popen(program, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        # The role's session ends before this, so nothing useful is cut off.
        limit = threading.Timer(SESSION_SECONDS + 300, child.kill)
        limit.start()
        try:
            try:
                child.stdin.write(given)
                child.stdin.close()
            except BrokenPipeError:
                pass  # the missing result says it
            for line in child.stdout:
                try:  # the test runner may write its own text before an object
                    found = json.loads(line[line.index('{'):])
                except ValueError:
                    continue
                if isinstance(found.get('attempt'), str):
                    self.note_attempt(found['attempt'])
                elif 'passed' in found:
                    result = found
            code = child.wait()
        finally:
            limit.cancel()
            child.kill()
            child.wait()
            child.stdout.close()
        if result is None:
            raise Failed('the trial program ended without a result')
        self.launches = result['launches']
        self.record('two real tasks, one accepted and one refused', result['passed'] is True and code == 0,
                    **{k: result.get(k) for k in ('seconds_to_start', 'halted', 'memory', 'outcome', 'exits')})

    def whole(self, account, approved, commit, controller, work, push):
        self.address, self.port = controller_address(controller)
        least = estimate(self.trial_program)
        if not least <= approved <= MAX_APPROVAL_USD:
            raise Failed(f'the approved amount must be between {least} and {MAX_APPROVAL_USD} USD')
        self.check_account(account)
        self.check_separation()
        stack = self.stack()
        if not stack:
            raise Failed('run `prepare` first')
        self.outputs = self.outputs_of(stack)
        if 'Cluster' in self.outputs or stack.get('StackStatus') != 'CREATE_COMPLETE':
            raise Failed('an earlier test still exists; run `delete` and `prepare` first')
        start = self.clock()
        expires = time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime(start + STACK_HOURS * 3600))
        problem = None
        try:
            (push or self.push)(commit)
            # A trial has no probe, but the template needs any image to become complete.
            self.deploy(self.digests['coding' if self.trial_program else 'probe'], expires)
            work()
        except (Failed, Refused, OSError, subprocess.SubprocessError, LookupError, ValueError,
                KeyboardInterrupt) as error:
            problem = str(error) or type(error).__name__
            self.say(f'STOPPED: {type(error).__name__}: {problem}')
        finally:
            self.say('deleting everything')
            self.delete()
        left = self.leftovers()
        self.record('nothing is left', not left, left=left)
        hours = (self.clock() - start) / 3600
        endpoints = TRIAL_ENDPOINTS if self.trial_program else ENDPOINTS
        return {'schema': 1, 'commit': commit, 'date': time.strftime('%Y-%m-%d', time.gmtime(start)),
                'passed': problem is None and all(r['passed'] for r in self.results), 'problem': problem,
                'launches': self.launches, 'hours': round(hours, 2), 'results': self.results,
                'estimated_usd_at_most': round(self.launches * TASK_SECONDS / 3600 * TASK_HOUR
                                               + endpoints * hours * USD['endpoint_hour'] + 0.05, 2)}


def cost(call, account, start, end):
    """What AWS charged between two days, without Lightsail. The question itself costs 0.01 USD."""
    found = call('sts', 'get-caller-identity')
    if found['Account'] != account:
        raise Failed('the AWS CLI is signed in to another account')
    days = call('ce', 'get-cost-and-usage', '--time-period', f'Start={start},End={end}', '--granularity', 'DAILY',
                '--metrics', 'UnblendedCost', '--filter',
                '{"Not":{"Dimensions":{"Key":"SERVICE","Values":["Amazon Lightsail"]}}}', '--group-by',
                'Type=DIMENSION,Key=USAGE_TYPE')['ResultsByTime']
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
    for name, text in (('prepare', 'create the free part and show its IPv6 range'),
                       ('run', 'complete it, test and delete'),
                       ('trial', 'complete it, start the separate trial program and delete'), ('delete', 'delete everything that a test left'),
                       ('cost', 'read the actual charge, at the earliest one day later')):
        command = commands.add_parser(name, help=text)
        command.add_argument('--account', required=True, help='12-digit number of the account for this test')
        if name == 'run':
            command.add_argument('--certificate-sha256', required=True, help='digest of its certificate (DER)')
        if name == 'trial':
            command.add_argument('program', nargs='+', help='after `--`: command that starts the program')
        if name in ('run', 'trial'):
            command.add_argument('--approved-usd', type=float, required=True)
            command.add_argument('--controller', required=True, help='worker listener as [IPv6 address]:port')
            command.add_argument('--report', type=pathlib.Path, required=True, help='new file for the result')
        if name == 'cost':
            command.add_argument('--start', required=True)
            command.add_argument('--end', required=True, help='the day after the last day')
    options = parser.parse_args()
    if options.command == 'estimate':
        print(json.dumps({'estimated_usd_at_most': estimate(), 'for_a_trial': estimate(True), 'prices_read': '2026-12-29', 'enforced_by_aws': False}))
        return 0
    test = Qualification()
    if options.command == 'cost':
        print(json.dumps(cost(aws, options.account, options.start, options.end), indent=2))
        return 0
    if options.command == 'prepare':
        print(json.dumps({'open_the_worker_port_only_for': test.prepare(options.account)}))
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
    given = (options.account, options.approved_usd, commit, options.controller)
    report = test.trial(*given, options.program) if options.command == 'trial' \
        else test.run(*given, options.certificate_sha256)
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
