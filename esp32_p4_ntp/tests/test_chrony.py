"""Test the real NTP engine with an isolated chronyd -x (never sets host time)."""
from pathlib import Path
import os
import pwd
import re
import shutil
import socket
import subprocess
import tempfile
import time

root = Path(__file__).resolve().parents[2]
if not shutil.which('chronyd') or not shutil.which('chronyc'):
    raise SystemExit('chronyd and chronyc are required for the optional interop test')
runtime='/run/chrony' if Path('/run/chrony').is_dir() and os.access('/run/chrony',os.W_OK) else None
with tempfile.TemporaryDirectory(prefix='p4-chrony-',dir=runtime) as folder:
    p = Path(folder)
    exe = str(p/'server')
    sources = ['tests/ntp_fixture.c', 'main/p4_interleave.c', 'main/p4_clock.c', 'main/p4_learning.c', 'main/p4_stability.c', 'main/p4_adaptive.c', 'main/p4_phase.c', 'main/p4_kalman.c', 'main/p4_rtc.c']
    command = ['cc', '-std=c11', '-Wall', '-Wextra', '-Werror', '-DRTC_32K_HOST_TEST=1',
               '-I'+str(root), '-I'+str(root/'esp32_p4_ntp/main')]
    command += [str(root/'esp32_p4_ntp'/s) for s in sources]
    command += [str(root/s) for s in ['rtc_32k.c', 'rtc_holdover.c', 'ntp_uncertainty.c']]
    subprocess.run(command+['-lm', '-o', exe], check=True)
    server = subprocess.Popen([exe], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    daemon = None
    try:
        port = int(server.stdout.readline().split()[1])
        with socket.socket(socket.AF_INET,socket.SOCK_DGRAM) as control:
            control.bind(('127.0.0.1',0));command_port=control.getsockname()[1]
        config = p/'chrony.conf'
        config.write_text(f'''server 127.0.0.1 port {port} iburst minpoll -4 maxpoll -4 xleave
port 0
cmdport {command_port}
bindcmdaddress 127.0.0.1
bindcmdaddress {p/'command.sock'}
cmdallow 127.0.0.1
opencommands ntpdata
pidfile {p/'chronyd.pid'}
driftfile {p/'drift'}
user {pwd.getpwuid(os.geteuid()).pw_name}
''')
        daemon = subprocess.Popen(['chronyd', '-x', '-d', '-f', str(config)],
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        end = time.monotonic()+25
        report = ''; details='No command socket appeared'
        while time.monotonic()<end:
            if daemon.poll() is not None:
                raise AssertionError(daemon.communicate()[1])
            if time.monotonic()<end:
                result = subprocess.run(['chronyc', '-h', '127.0.0.1', '-p', str(command_port), 'ntpdata', '127.0.0.1'],
                                        capture_output=True, text=True, timeout=3)
                report = result.stdout;details=result.stderr
                if re.search(r'Interleaved\s*:\s*Yes', report):
                    break
            time.sleep(.25)
        assert re.search(r'Interleaved\s*:\s*Yes', report), report+details
        assert re.search(r'Total valid RX\s*:\s*[1-9]', report), report
    finally:
        if daemon:
            daemon.terminate()
            try:
                daemon.wait(timeout=5)
            except subprocess.TimeoutExpired:
                daemon.kill(); daemon.wait()
        if daemon and daemon.stderr:
            diagnostic=daemon.stderr.read()
            if not re.search(r'Interleaved\s*:\s*Yes',report): print(diagnostic)
        server.terminate()
        try:
            stdout, stderr = server.communicate(timeout=5)
        except subprocess.TimeoutExpired:
            server.kill(); stdout, stderr = server.communicate()
        if not re.search(r'Interleaved\s*:\s*Yes',report): print('Fixture:',stdout,stderr)
    assert server.returncode == 0, stderr
    match = re.search(r'basic=(\d+) interleaved=(\d+)', stdout)
    assert match and int(match[1])>0 and int(match[2])>0, stdout
    print('P4 chrony interop: isolated chronyd -x accepted interleaved NTP; '+match[0])
