"""Compares the monitor with Windows' counters while Chrome loads a GPU.
Usage: python readings_test.py path/to/pc-monitor.exe"""
from one_at_a_time import wait_for_turn
import json, os, shutil, statistics, subprocess, sys, tempfile, threading, time, urllib.request

EXE = os.path.abspath(sys.argv[1])
PORT, ROUNDS, LOAD_FROM = 18700, 10, 2
LOAD_PAGE = """<canvas id=c width=1600 height=1200></canvas><script>
const g=c.getContext('webgl',{powerPreference:'high-performance'}),p=g.createProgram();
for(const [t,s] of [[g.VERTEX_SHADER,'attribute vec2 a;void main(){gl_Position=vec4(a,0,1);}'],[g.FRAGMENT_SHADER,'precision highp float;uniform float t;void main(){float x=gl_FragCoord.x*.001+t;for(int i=0;i<400;i++){x=sin(x*1.3+cos(x));}gl_FragColor=vec4(x,x,x,1);}']]){const h=g.createShader(t);g.shaderSource(h,s);g.compileShader(h);g.attachShader(p,h)}
g.linkProgram(p);g.useProgram(p);g.bindBuffer(g.ARRAY_BUFFER,g.createBuffer());g.bufferData(g.ARRAY_BUFFER,new Float32Array([-1,-1,3,-1,-1,3]),g.STATIC_DRAW);g.enableVertexAttribArray(0);g.vertexAttribPointer(0,2,g.FLOAT,false,0,0);
const u=g.getUniformLocation(p,'t');(function f(n){g.uniform1f(u,n*.001);for(let k=0;k<14;k++)g.drawArrays(g.TRIANGLES,0,3);requestAnimationFrame(f)})(0)</script>"""
COUNTERS = r"""1..%d|%%{$c=(Get-Counter '\Processor(_Total)\%% Processor Time','\Memory\Available Bytes','\PhysicalDisk(_Total)\%% Idle Time','\GPU Engine(*)\Utilization Percentage','\GPU Adapter Memory(*)\Dedicated Usage' -SampleInterval 2).CounterSamples
$e=@{};$c|?{$_.InstanceName -match '^pid_.*(luid_.*_eng_\d+)_'}|%%{$k=$_.InstanceName -replace '^pid_\d+_(luid_.*_eng_\d+)_.*','$1';$e[$k]+=$_.CookedValue}
@{cpu=$c[0].CookedValue;free=$c[1].CookedValue;busy=100-$c[2].CookedValue;gpu=($e.Values|measure -Max).Maximum;vram=($c|?{$_.Path -like '*dedicated*'}|measure CookedValue -Sum).Sum}|ConvertTo-Json -Compress}""" % ROUNDS


def main():
    samples, rows = [], []

    def watch():
        try:
            for line in urllib.request.urlopen(f"http://127.0.0.1:{PORT}/stream", timeout=60):
                if line.startswith(b"data:"):
                    samples.append((time.time(), json.loads(line[5:])))
        except OSError:
            pass

    folder = tempfile.mkdtemp(prefix="pc-monitor-load-")
    page = os.path.join(folder, "load.html")
    with open(page, "w") as f:
        f.write(LOAD_PAGE)
    monitor, chrome = subprocess.Popen([EXE, f"127.0.0.1:{PORT}"]), None
    try:
        time.sleep(1)
        threading.Thread(target=watch, daemon=True).start()
        windows = subprocess.Popen(["powershell", "-NoProfile", "-Command", COUNTERS], stdout=subprocess.PIPE, text=True)
        print("each pair is monitor / Windows; short spikes differ because the 2 s windows do not line up")
        print("       CPU %          disk busy %        free RAM MB        busiest GPU %       all VRAM MB")
        for i, line in enumerate(windows.stdout):
            now, w = time.time(), json.loads(line)
            if i == LOAD_FROM:
                chrome = subprocess.Popen([
                    os.path.join(os.environ["ProgramFiles"], r"Google\Chrome\Application\chrome.exe"), "--headless=new",
                    f"--user-data-dir={folder}", "--no-first-run", "--force_high_performance_gpu", page], stderr=subprocess.DEVNULL)
            m = min(samples, key=lambda s: abs(s[0] - now))[1]
            pairs = [(m["cpu"], w["cpu"]), (max(d["busy"] for d in m["disks"]), w["busy"]),
                     ((m["ram"][1] - m["ram"][0]) / 2**20, w["free"] / 2**20),
                     (max(g["load"] for g in m["gpus"]), w["gpu"]), (sum(g["vram"][0] for g in m["gpus"]) / 2**20, w["vram"] / 2**20)]
            rows.append(pairs)
            print("  ".join(f"{a:7.1f} /{b:8.1f}" for a, b in pairs))
    finally:
        monitor.kill()
        if chrome:
            subprocess.run(["taskkill", "/PID", str(chrome.pid), "/T", "/F"], capture_output=True)
        time.sleep(1)
        shutil.rmtree(folder, ignore_errors=True)
    # The median of the last 5 rows, because the GPU load has settled and single spikes do not count.
    gap = [statistics.median(abs(row[i][0] - row[i][1]) for row in rows[-5:]) for i in range(5)]
    limits = {
        "CPU within 5 points": gap[0] <= 5, "disk busy within 5 points": gap[1] <= 5, "free RAM within 100 MB": gap[2] <= 100,
        "busiest GPU within 5 points": gap[3] <= 5, "VRAM within 50 MB": gap[4] <= 50,
        "the GPU was really loaded": statistics.median(row[3][1] for row in rows[-5:]) > 20,
    }
    for name, ok in limits.items():
        print("ok  " if ok else "FAIL", name)
    sys.exit(0 if len(rows) == ROUNDS and all(limits.values()) else 1)


turn = wait_for_turn()
main()
