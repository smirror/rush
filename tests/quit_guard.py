"""macOS test helper: keep intentional SIGQUIT deaths out of the crash reporter.

A default SIGQUIT raises EXC_CRASH while the process exits. Unless an exception
port acknowledges it, the host reporter writes an .ips file and may show a dialog,
even with RLIMIT_CORE 0. Task exception ports are inherited by fork, exec and
posix_spawn, so run() gives one to the command it spawns and its descendants,
without changing its own ports. fork does not copy port rights, so posix_spawn
installs it rather than a pre-exec hook. arm() proves from inside a process that
its inherited port is live and belongs to this run.
Signals, dispositions and wait statuses are unchanged. Other fatal signals are
declined, so real crashes are still reported.
"""
import ctypes
import os
import platform
import secrets
import signal
import sys
import time

U32 = ctypes.c_uint32
EXC_CRASH = 10
EXC_MASK_CRASH = 1 << EXC_CRASH
# EXCEPTION_IDENTITY_PROTECTED | MACH_EXCEPTION_CODES: no task port is sent.
BEHAVIOR = 4 | 0x80000000
# mach_exception_raise_identity_protected in <mach/mach_exc.defs>.
RAISE_ID = 2408
MPO_INSERT_SEND_RIGHT = 0x10
MPO_EXCEPTION_PORT = 0x8000
MACH_PORT_RIGHT_RECEIVE = 1
MACH_SEND_MSG = 1
MACH_RCV_MSG = 2
MACH_SEND_TIMEOUT = 0x10
MACH_RCV_TIMEOUT = 0x100
MACH_RCV_TIMED_OUT = 0x10004003
KERN_SUCCESS, KERN_FAILURE = 0, 5
NDR = (ctypes.c_ubyte * 8)(0, 0, 0, 0, 1)  # Little-endian NDR_record.
PROBE_ID = 0x71756974
# Set only by run(): without it, no exception port is ever probed.
CONTEXT = 'RUSH_QUIT_GUARD'


class Header(ctypes.Structure):
    _fields_ = [('bits', U32), ('size', U32), ('remote', U32), ('local', U32),
                ('voucher', U32), ('id', ctypes.c_int32)]


class Request(ctypes.Structure):
    _layout_ = 'ms'
    _pack_ = 4
    _fields_ = [('head', Header), ('descriptors', U32), ('task_token', U32 * 3),
                ('ndr', ctypes.c_ubyte * 8), ('thread_id', ctypes.c_uint64),
                ('exception', ctypes.c_int32), ('code_count', U32),
                ('code', ctypes.c_int64 * 2), ('trailer', ctypes.c_ubyte * 64)]


class Reply(ctypes.Structure):
    _fields_ = [('head', Header), ('ndr', ctypes.c_ubyte * 8),
                ('result', ctypes.c_int32)]


class PortOptions(ctypes.Structure):
    _fields_ = [('flags', U32), ('qlimit', U32), ('reserved', ctypes.c_uint64 * 2)]


class Probe(ctypes.Structure):
    _fields_ = [('head', Header), ('token', ctypes.c_char * 32),
                ('trailer', ctypes.c_ubyte * 64)]


def check(code, action):
    if code:
        raise OSError(f'{action}: error {code:#x}')


def this_task(lib):
    return U32.in_dll(lib, 'mach_task_self_')


def arm():
    """Prove this task's crash port reaches its run(). False: not inside one."""
    token = os.environ.get(CONTEXT)
    if token is None:
        return False
    lib = ctypes.CDLL(None)
    task = this_task(lib)
    masks, ports, behaviors, flavors = ((U32 * 32)() for _ in range(4))
    count = U32(32)
    code = lib.task_get_exception_ports(
        task, EXC_MASK_CRASH, masks, ctypes.byref(count),
        ports, behaviors, flavors)
    check(code, 'task_get_exception_ports')
    held = [i for i in range(count.value) if ports[i]]
    try:
        # Probe nothing but a lone recipient of the kind run() installs.
        if [behaviors[i] for i in held] != [BEHAVIOR]:
            raise RuntimeError('quit guard: crash recipient missing')
        probe(lib, ports[held[0]], token)
    finally:
        for i in held:
            lib.mach_port_deallocate(task, ports[i])
    return True


def probe(lib, port, token):
    """Round-trip a harmless message; only this run's guard accepts the token."""
    local = lib.mach_reply_port()
    try:
        # COPY_SEND to the recipient, MAKE_SEND_ONCE for its answer.
        size = Probe.trailer.offset
        head = Header(19 | 21 << 8, size, port, local, 0, PROBE_ID)
        message = Probe(head, token.encode())
        code = lib.mach_msg(
            ctypes.byref(message), MACH_SEND_MSG | MACH_SEND_TIMEOUT, size,
            0, 0, 5000, 0)
        check(code, 'probe send')
        buffer = Request()
        code = lib.mach_msg(
            ctypes.byref(buffer), MACH_RCV_MSG | MACH_RCV_TIMEOUT, 0,
            ctypes.sizeof(buffer), local, 5000, 0)
        check(code, 'probe receive')
        answer = Reply.from_buffer(buffer)
        if (answer.head.id, answer.result) != (PROBE_ID + 100, KERN_SUCCESS):
            raise RuntimeError('quit guard: probe rejected')
    finally:
        lib.mach_port_mod_refs(this_task(lib), local, MACH_PORT_RIGHT_RECEIVE, -1)


def receive_port(lib):
    port = U32()
    # Newer kernels have a dedicated exception port type; older ones reject it.
    for kind in (MPO_EXCEPTION_PORT, 0):
        options = PortOptions(MPO_INSERT_SEND_RIGHT | kind)
        code = lib.mach_port_construct(
            this_task(lib), ctypes.byref(options), ctypes.c_uint64(0),
            ctypes.byref(port))
        if not code:
            return port
    check(code, 'mach_port_construct')


def classify(request, token):
    """'probe' or 'quit' for the two expected messages, otherwise 'other'."""
    head = request.head
    if (head.id, head.size) == (PROBE_ID, Probe.trailer.offset):
        return 'probe' if Probe.from_buffer(request).token == token else 'other'
    actual = (head.id, head.size, request.descriptors, request.exception,
              request.code_count)
    expected = (RAISE_ID, Request.trailer.offset, 1, EXC_CRASH, 2)
    # EXC_CRASH keeps the fatal signal in bits 24-31 of the first code.
    if actual == expected and (request.code[0] >> 24) & 0xff == signal.SIGQUIT:
        return 'quit'
    return 'other'


def serve(lib, port, token):
    """Answer one message. None: idle; otherwise what classify() found."""
    request = Request()
    code = lib.mach_msg(
        ctypes.byref(request), MACH_RCV_MSG | MACH_RCV_TIMEOUT, 0,
        ctypes.sizeof(request), port, 100, 0)
    if code == MACH_RCV_TIMED_OUT:
        return None
    check(code, 'mach_msg receive')
    kind = classify(request, token)
    head = Header(request.head.bits & 0x1f, ctypes.sizeof(Reply),
                  request.head.remote, 0, 0, request.head.id + 100)
    # Release the task identity token and any other rights, except the reply's.
    request.head.remote = 0
    lib.mach_msg_destroy(ctypes.byref(request))
    if head.remote:
        # Failure passes an exception on to the host's usual crash reporter.
        result = KERN_FAILURE if kind == 'other' else KERN_SUCCESS
        reply = Reply(head, NDR, result)
        code = lib.mach_msg(
            ctypes.byref(reply), MACH_SEND_MSG | MACH_SEND_TIMEOUT, head.size,
            0, 0, 1000, 0)
        check(code, 'mach_msg reply')
    return kind


def strings(values):
    encoded = [os.fsencode(value) for value in values]
    return (ctypes.c_char_p * (len(encoded) + 1))(*encoded, None)


def spawn(lib, port, command, environment):
    """posix_spawn command with port as its EXC_CRASH recipient."""
    attributes = ctypes.c_void_p()
    code = lib.posix_spawnattr_init(ctypes.byref(attributes))
    check(code, 'posix_spawnattr_init')
    try:
        # THREAD_STATE_NONE: identity-only behaviors carry no thread state.
        flavor = 5 if platform.machine() == 'arm64' else 13
        code = lib.posix_spawnattr_setexceptionports_np(
            ctypes.byref(attributes), EXC_MASK_CRASH, port, U32(BEHAVIOR), flavor)
        check(code, 'posix_spawnattr_setexceptionports_np')
        argv = strings(command)
        envp = strings(f'{key}={value}' for key, value in environment.items())
        pid = ctypes.c_int()
        code = lib.posix_spawn(
            ctypes.byref(pid), argv[0], None, ctypes.byref(attributes), argv, envp)
        check(code, 'posix_spawn')
        return pid.value
    finally:
        lib.posix_spawnattr_destroy(ctypes.byref(attributes))


def run(expected, command):
    """Run command, requiring success and exactly the expected SIGQUIT deaths."""
    lib = ctypes.CDLL(None)
    port = receive_port(lib)
    token = secrets.token_hex(16)
    pid, status, failure, acknowledged = None, None, None, 0
    try:
        sys.stdout.flush()
        # Setup errors raise before the command, and therefore any signal, starts.
        pid = spawn(lib, port, command, {**os.environ, CONTEXT: token})
        deadline = time.monotonic() + 60
        while True:
            kind = serve(lib, port, token.encode())
            acknowledged += kind == 'quit'
            if kind == 'other' or acknowledged > expected:
                failure = 'unexpected exception or message'
            if status is None:
                done, result = os.waitpid(pid, os.WNOHANG)
                if done:
                    status = os.waitstatus_to_exitcode(result)
                    # Dying orphans can trail the command: drain before closing.
                    deadline = time.monotonic() + 5
            late = time.monotonic() > deadline
            if status is None:
                if failure or late:
                    failure = failure or 'timed out'
                    # Allow no further test signals, but keep answering.
                    os.kill(pid, signal.SIGKILL)
            elif late or (kind is None and (failure or acknowledged >= expected)):
                break
    finally:
        if pid is not None and status is None:
            os.kill(pid, signal.SIGKILL)
            os.waitpid(pid, 0)
        lib.mach_port_destruct(this_task(lib), port, -1, ctypes.c_uint64(0))
    if failure or status or acknowledged != expected:
        raise RuntimeError(
            f'quit guard: {failure or "failed"}: status {status}, '
            f'{acknowledged}/{expected} SIGQUIT deaths')
    print(f'quit guard: {acknowledged}/{expected} SIGQUIT deaths acknowledged')
