"""在一次性的 Windows 虚拟机上，照主程序的样子把手机屏组件用一遍（F-1125，只在 CI 跑）。

用法：python test-windows-phone-component.py fesilent-mouse.exe
会装、卸显示驱动，改这台机器的显示设置。
"""
import ctypes, json, os, queue, subprocess, sys, tempfile, threading, time

EXE = os.path.abspath(sys.argv[1])
WORK = tempfile.mkdtemp(prefix="fm-phone-")
LOG = os.path.join(WORK, "phone-screen.log")
ENV = {**os.environ, "FESILENT_PHONE_DATA": WORK, "FESILENT_PHONE_LOG": LOG}
SM_CMONITORS = 80


def screens():
    return ctypes.windll.user32.GetSystemMetrics(SM_CMONITORS)


def settings():
    done = subprocess.run([EXE, "--phone-screen-helper", "--settings"], env=ENV, capture_output=True, timeout=30)
    assert done.returncode == 0, done
    return json.loads(done.stdout.decode("utf-8"))["settings"]


class Component:
    def __init__(self):
        self.proc = subprocess.Popen([EXE, "--phone-screen-helper"], env=ENV,
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.lines = queue.Queue()
        threading.Thread(target=self._read, daemon=True).start()

    def _read(self):
        for line in self.proc.stdout:
            self.lines.put(json.loads(line.decode("utf-8")))
        self.lines.put(None)

    def say(self, **command):
        self.proc.stdin.write(json.dumps(command).encode() + b"\n")
        self.proc.stdin.flush()

    def wait(self, what, ready, seconds):
        """等它报出 `ready` 认可的状态。"""
        started = time.monotonic()
        while True:
            left = seconds - (time.monotonic() - started)
            try:
                state = self.lines.get(timeout=max(left, 0.01))
            except queue.Empty:
                raise SystemExit(f"{seconds} 秒内没等到：{what}")
            if state is None:
                raise SystemExit(f"组件自己退出了，没等到：{what}")
            print(f"  {time.monotonic() - started:5.1f} 秒", json.dumps(state, ensure_ascii=False), flush=True)
            if state["problem"]:
                raise SystemExit(f"组件报错：{state['problem']}")
            if ready(state):
                print("✓", what, flush=True)
                return

    def close(self):
        """主程序退出、崩溃，它看到的都是标准输入断了。"""
        self.proc.stdin.close()
        assert self.proc.wait(timeout=30) == 0, "退出时没能断开手机屏"


def ready(state):
    return state["trusted"] and state["screen"] == "ready"


def use(before):
    phone = Component()
    phone.wait("还没装驱动，请用户装", lambda s: not s["trusted"] and not s["installing"], 20)
    phone.say(command="installDriver")
    phone.wait("说正在装", lambda s: s["installing"], 10)
    phone.wait("装好就接上屏", ready, 90)
    assert screens() == before + 1, "Windows 没有多出一块屏"
    phone.say(command="setZoom", value=1)
    phone.wait("换文字大小", lambda s: s["settings"]["zoom"] == 1, 20)
    phone.say(command="setDevice", model="Apple iPhone Duo 内屏")
    phone.wait("换型号", lambda s: s["settings"]["device"] == "iPhone Duo 内屏" and ready(s), 20)
    assert screens() == before + 1
    phone.close()
    assert screens() == before, "关掉以后屏还在"

    again = Component()
    again.wait("再打开不用装，直接有屏", ready, 20)
    assert screens() == before + 1
    again.proc.kill()
    again.proc.wait(timeout=10)
    print("组件被强行结束以后，屏：", screens(), flush=True)
    after = Component()
    after.wait("崩溃以后重新打开", ready, 20)
    assert screens() == before + 1
    after.close()
    assert screens() == before
    kept = settings()
    assert (kept["device"], kept["zoom"], kept["driver"]) == ("iPhone Duo 内屏", 1, True), kept


def main():
    before = screens()
    fresh = settings()
    print("一开始：", fresh, "屏：", before, flush=True)
    assert not fresh["driver"], "这台机器上不该有驱动"
    try:
        use(before)
    finally:
        removed = subprocess.run([EXE, "--phone-display", "uninstall"], env=ENV, timeout=90).returncode
        print("卸驱动：", removed, flush=True)
        if os.path.exists(LOG):
            print("组件的日志：", open(LOG, encoding="utf-8").read(), sep="\n", flush=True)
    assert removed == 0, "没卸掉"
    assert not settings()["driver"], "卸完还说装着"
    assert screens() == before
    print("手机屏组件整套可用")


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    main()
