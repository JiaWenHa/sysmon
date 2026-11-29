#!/usr/bin/env python3
"""Smoke-test harness: run sysmon in a pty, feed keys, capture the rendered
screen via pyte (a real terminal emulator), and print the resulting text."""
import os, pty, time, select, struct, fcntl, termios, sys, codecs

import pyte

BIN = './target/release/sysmon'


def run_scenario(keys, snapshot_at, quit_at, rows=40, cols=130):
    """keys: list of (delay_seconds, string). Snapshot the screen at snapshot_at.
    Send 'q' at quit_at. Return the list of screen rows (text)."""
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir('/home/jason/deepseek_ws/sysmon')
        os.execv(BIN, [BIN])

    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack('HHHH', rows, cols, 0, 0))
    screen = pyte.Screen(cols, rows)
    stream = pyte.Stream(screen)
    decoder = codecs.getincrementaldecoder('utf-8')('replace')

    start = time.time()
    keys = sorted(keys, key=lambda k: k[0])
    ki = 0
    snapshot = None
    sent_quit = False

    while time.time() - start < quit_at + 1.0:
        now = time.time() - start
        while ki < len(keys) and now >= keys[ki][0]:
            os.write(fd, keys[ki][1].encode())
            ki += 1
        if not sent_quit and now >= quit_at:
            os.write(fd, b'q')
            sent_quit = True
        if snapshot is None and now >= snapshot_at:
            snapshot = screen.display[:]
        r, _, _ = select.select([fd], [], [], 0.05)
        if fd in r:
            try:
                data = os.read(fd, 65536)
            except OSError:
                break
            if not data:
                break
            text = decoder.decode(data)
            if text:
                stream.feed(text)
    try:
        os.close(fd)
        os.waitpid(pid, 0)
    except Exception:
        pass
    return snapshot if snapshot is not None else screen.display[:]


def show(name, rows):
    print('=' * 90)
    print(f'### {name}')
    print('=' * 90)
    if rows is None:
        print('(no snapshot)')
        return
    for r in rows:
        print(r.rstrip())


if __name__ == '__main__':
    # 1. Overview page (default): check CPU sparkline + per-core barchart labels
    show('overview', run_scenario([], snapshot_at=4.0, quit_at=5.0))

    # 2. CPU page ('2'): check per-core barchart + CPU history sparkline
    show('cpu page', run_scenario([(1.0, '2')], snapshot_at=5.0, quit_at=6.0))

    # 3. Services page ('5'): list services
    show('services', run_scenario([(1.0, '5')], snapshot_at=5.0, quit_at=6.0))

    # 4. Services search: '5' then '/' then type 'ssh'
    show('services search ssh',
         run_scenario([(1.0, '5'), (2.5, '/'), (2.7, 's'), (2.8, 's'), (2.9, 'h')],
                      snapshot_at=4.5, quit_at=5.5))

    # 5. Service detail popup: '5' then Enter
    show('service detail popup',
         run_scenario([(1.0, '5'), (3.0, '\r')], snapshot_at=5.0, quit_at=6.0))

    # 6. Process detail popup: '4' then Enter
    show('process detail popup',
         run_scenario([(1.0, '4'), (3.0, '\r')], snapshot_at=5.0, quit_at=6.0))

    # 7. Process search: '4' then '/' then type 'systemd'
    show('process search systemd',
         run_scenario([(1.0, '4'), (2.5, '/'), (2.7, 's'), (2.8, 'y'), (2.9, 's'),
                       (3.0, 't'), (3.1, 'e'), (3.2, 'm'), (3.3, 'd')],
                      snapshot_at=5.0, quit_at=6.0))

    # 8. USB page ('8'): list USB devices + negotiated link speed
    show('usb page',
         run_scenario([(1.0, '8')], snapshot_at=7.0, quit_at=8.0))

    # 9. Logs page ('9'): journal grouped by day
    show('logs page',
         run_scenario([(1.0, '9')], snapshot_at=4.0, quit_at=5.0))

    # 10. Commands page ('0'): shell history grouped by day
    show('commands page',
         run_scenario([(1.0, '0')], snapshot_at=4.0, quit_at=5.0))

    # 11. Network page ('7'): interface list
    show('network page',
         run_scenario([(1.0, '7')], snapshot_at=4.0, quit_at=5.0))

    # 12. Network edit popup: '7' then 'e'
    show('network edit popup',
         run_scenario([(1.0, '7'), (2.5, 'e')], snapshot_at=4.5, quit_at=5.5))


    # 13. Logs keyword filter: '9' then '/' then type 'systemd'
    show('logs filter systemd',
         run_scenario([(1.0, '9'), (2.5, '/'), (2.7, 's'), (2.8, 'y'), (2.9, 's'),
                       (3.0, 't'), (3.1, 'e'), (3.2, 'm'), (3.3, 'd')],
                      snapshot_at=5.0, quit_at=6.0))

    # 14. Commands date picker popup: '0' then 'd'
    show('commands date picker',
         run_scenario([(1.0, '0'), (2.5, 'd')], snapshot_at=4.5, quit_at=5.5))

    # 15. Commands date select (pick first day): '0' then 'd' then Enter, then 'G'
    show('commands day selected + G',
         run_scenario([(1.0, '0'), (2.5, 'd'), (3.0, '\r'), (3.5, 'G')],
                      snapshot_at=5.0, quit_at=6.0))


    # 16. Logs delete confirm flow: '9' then 'd' (date picker) then 'x' (confirm)
    show('logs delete confirm',
         run_scenario([(1.0, '9'), (2.5, 'd'), (3.0, 'x')],
                      snapshot_at=3.5, quit_at=4.5))

    # 17. Commands delete confirm flow: '0' then 'd' then 'x'
    show('commands delete confirm',
         run_scenario([(1.0, '0'), (2.5, 'd'), (3.0, 'x')],
                      snapshot_at=3.5, quit_at=4.5))


    # 18. Help exit: '?' opens help, 'q' must CLOSE help (not quit), then '5' still works
    show('help exit (q closes help, not quit)',
         run_scenario([(1.0, '?'), (2.5, 'q'), (3.0, '5')],
                      snapshot_at=4.5, quit_at=5.5))

    # 19. Logs date picker: '9' then 'd' must show MULTIPLE days (not just one)
    show('logs date picker multi-day',
         run_scenario([(1.0, '9'), (2.5, 'd')],
                      snapshot_at=4.5, quit_at=5.5))


    # 20. Network page now also lists listening ports + owning process
    show('network ports',
         run_scenario([(1.0, '7')], snapshot_at=4.0, quit_at=5.0))

    # 21. Service action (start) as non-root: must surface an error toast
    show('service start toast (non-root)',
         run_scenario([(1.0, '5'), (2.5, 't')], snapshot_at=3.2, quit_at=4.5))
