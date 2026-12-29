"""Measures CPU and memory with 0, 1 and 4 viewers. Usage: python cost_test.py path/to/pc-monitor.exe"""
from one_at_a_time import wait_for_turn
import ctypes, http.client, os, subprocess, sys, threading, time
from ctypes import wintypes

EXE = os.path.abspath(sys.argv[1])
VIEWERS, SECONDS, PORT = (0, 1, 4), 30, 18600
kernel32, psapi = ctypes.WinDLL("kernel32"), ctypes.WinDLL("psapi")


class Memory(ctypes.Structure):
    _fields_ = [("size", wintypes.DWORD), ("faults", wintypes.DWORD)] + [
        (n, ctypes.c_size_t) for n in ("peak_total", "total", "a", "b", "c", "d", "e", "f", "commit", "private", "shared")]


def memory(process):
    m = Memory(size=ctypes.sizeof(Memory))
    assert psapi.GetProcessMemoryInfo(wintypes.HANDLE(int(process._handle)), ctypes.byref(m), m.size)
    return m


def cycles(process):
    value = ctypes.c_uint64()
    assert kernel32.QueryProcessCycleTime(wintypes.HANDLE(int(process._handle)), ctypes.byref(value))
    return value.value


def watch(port, updates):
    try:
        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
        connection.request("GET", "/stream")
        for line in connection.getresponse():
            if line.startswith(b"data:"):
                updates.append(time.time())
    except OSError:
        pass


def main():
    size = os.path.getsize(EXE) // 1024
    print(f"size of exe: {size} KB")
    speed, private, received = {}, {}, {}
    processes = [subprocess.Popen([EXE, f"127.0.0.1:{PORT + i}"]) for i in range(len(VIEWERS))]
    try:
        time.sleep(1)
        updates = [[] for _ in VIEWERS]
        for i, viewers in enumerate(VIEWERS):
            for _ in range(viewers):
                threading.Thread(target=watch, args=(PORT + i, updates[i]), daemon=True).start()
        time.sleep(4)
        before = [(cycles(p), len(u)) for p, u in zip(processes, updates)]
        time.sleep(SECONDS)
        print("viewers  updates  million cycles/s  private KB  total KB  commit KB")
        for viewers, p, u, (c, n) in zip(VIEWERS, processes, updates, before):
            m = memory(p)
            speed[viewers], private[viewers], received[viewers] = (cycles(p) - c) / 1e6 / SECONDS, m.private // 1024, len(u) - n
            print(f"{viewers:7}{len(u) - n:9}{(cycles(p) - c) / 1e6 / SECONDS:18.2f}{m.private // 1024:12}{m.total // 1024:10}{m.commit // 1024:11}")
    finally:
        for p in processes:
            p.kill()
    limits = {
        "exe at most 1024 KB": size <= 1024,
        "private memory with 1 viewer at most 2048 KB": private[1] <= 2048,
        "no viewer: at most 0.2 million cycles/s": speed[0] <= 0.2,
        "1 viewer: at most 10 million cycles/s": speed[1] <= 10,
        "4 viewers: at most 1.5 times 1 viewer": speed[4] <= 1.5 * speed[1],
        "updates arrive every 2 s": 14 <= received[1] <= 16 and 56 <= received[4] <= 64,
    }
    for name, ok in limits.items():
        print("ok  " if ok else "FAIL", name)
    sys.exit(0 if all(limits.values()) else 1)


turn = wait_for_turn()
main()
