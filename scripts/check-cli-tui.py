"""Exercise the actual CLI through Windows ConPTY, without using personal CLI data."""
import argparse
import ctypes as C
from ctypes import wintypes as W
from pathlib import Path
import os
import re
import subprocess
import tempfile
from threading import Condition, Thread
from time import perf_counter
import math


class Coord(C.Structure):
    _fields_ = [("x", C.c_short), ("y", C.c_short)]


class StartupInfo(C.Structure):
    _fields_ = [
        ("cb", W.DWORD), ("reserved", W.LPWSTR), ("desktop", W.LPWSTR),
        ("title", W.LPWSTR), ("x", W.DWORD), ("y", W.DWORD),
        ("width", W.DWORD), ("height", W.DWORD), ("width_chars", W.DWORD),
        ("height_chars", W.DWORD), ("fill", W.DWORD), ("flags", W.DWORD),
        ("show", W.WORD), ("reserved_bytes", W.WORD), ("reserved_data", W.LPVOID),
        ("stdin", W.HANDLE), ("stdout", W.HANDLE), ("stderr", W.HANDLE),
    ]


class StartupInfoEx(C.Structure):
    _fields_ = [("info", StartupInfo), ("attributes", W.LPVOID)]


class ProcessInfo(C.Structure):
    _fields_ = [
        ("process", W.HANDLE), ("thread", W.HANDLE),
        ("process_id", W.DWORD), ("thread_id", W.DWORD),
    ]


class ConPty:
    def __init__(self, exe, workspace, data, width, model=None, timing_file=None, color=False):
        self.k = C.WinDLL("kernel32", use_last_error=True)
        self.signatures()
        self.reader = None
        self.process = None
        self.input = W.HANDLE()
        self.output = W.HANDLE()
        self.console = W.HANDLE()
        self.wakeup = Condition()
        self.transcript = bytearray()
        self.eof = False

        child_input, child_output = W.HANDLE(), W.HANDLE()
        try:
            self.ok(self.k.CreatePipe(C.byref(child_input), C.byref(self.input), None, 0))
            self.ok(self.k.CreatePipe(C.byref(self.output), C.byref(child_output), None, 0))
            self.hresult(self.k.CreatePseudoConsole(Coord(width, 24), child_input, child_output, 0, C.byref(self.console)))
            self.reader = Thread(target=self.read, daemon=True)
            self.reader.start()
            self.start(exe, workspace, data, model, timing_file, color)
        except BaseException:
            self.release(child_input)
            self.release(child_output)
            self.close()
            raise
        self.release(child_input)
        self.release(child_output)

    def signatures(self):
        k = self.k
        handle = W.HANDLE
        ptr = W.LPVOID
        dword = W.DWORD
        size = C.c_size_t
        for name, args, result in [
            ("CreatePipe", [C.POINTER(handle), C.POINTER(handle), ptr, dword], W.BOOL),
            ("CreatePseudoConsole", [Coord, handle, handle, dword, C.POINTER(handle)], C.c_long),
            ("ResizePseudoConsole", [handle, Coord], C.c_long),
            ("ClosePseudoConsole", [handle], None),
            ("InitializeProcThreadAttributeList", [ptr, dword, dword, C.POINTER(size)], W.BOOL),
            ("DeleteProcThreadAttributeList", [ptr], None),
            ("UpdateProcThreadAttribute", [ptr, dword, size, ptr, size, ptr, ptr], W.BOOL),
            ("CreateProcessW", [W.LPCWSTR, W.LPWSTR, ptr, ptr, W.BOOL, dword, ptr, W.LPCWSTR, C.POINTER(StartupInfoEx), C.POINTER(ProcessInfo)], W.BOOL),
            ("ReadFile", [handle, ptr, dword, C.POINTER(dword), ptr], W.BOOL),
            ("WriteFile", [handle, ptr, dword, C.POINTER(dword), ptr], W.BOOL),
            ("WaitForSingleObject", [handle, dword], dword),
            ("GetExitCodeProcess", [handle, C.POINTER(dword)], W.BOOL),
            ("TerminateProcess", [handle, W.UINT], W.BOOL),
            ("CloseHandle", [handle], W.BOOL),
        ]:
            method = getattr(k, name)
            method.argtypes, method.restype = args, result

    @staticmethod
    def ok(result):
        if not result:
            raise C.WinError(C.get_last_error())

    @staticmethod
    def hresult(result):
        if result < 0:
            raise OSError(f"ConPTY HRESULT {result & 0xffffffff:#x}")

    def start(self, exe, workspace, data, model, timing_file, color):
        size = C.c_size_t()
        self.k.InitializeProcThreadAttributeList(None, 1, 0, C.byref(size))
        attributes = C.create_string_buffer(size.value)
        self.ok(self.k.InitializeProcThreadAttributeList(attributes, 1, 0, C.byref(size)))
        try:
            pseudo_console_attribute = 0x00020016
            self.ok(self.k.UpdateProcThreadAttribute(attributes, 0, pseudo_console_attribute,
                                                     self.console, C.sizeof(self.console), None, None))
            options = StartupInfoEx()
            options.info.cb = C.sizeof(options)
            # Null standard handles let ConPTY assign console handles even if this
            # Python process has redirected standard streams.
            options.info.flags = 0x100
            options.attributes = C.cast(attributes, W.LPVOID)
            env = {**os.environ, "OPEN_HARNESS_DATA_DIR": str(data)}
            if color:
                env.pop("NO_COLOR", None)
                env["TERM"] = "xterm-256color"
            else:
                env["NO_COLOR"] = "1"
            if timing_file:
                env["OPEN_HARNESS_TIMING_FILE"] = str(timing_file)
            env_block = C.create_unicode_buffer("\0".join(
                f"{key}={value}" for key, value in sorted(env.items(), key=lambda item: item[0].upper())
            ) + "\0\0")
            command = [str(exe), "--workspace", str(workspace)]
            if model:
                command.extend(["--model", model])
            cmd = C.create_unicode_buffer(subprocess.list2cmdline(command))
            info = ProcessInfo()
            self.started = perf_counter()
            self.ok(self.k.CreateProcessW(str(exe), cmd, None, None, False, 0x00080000 | 0x400, env_block,
                                          str(workspace), C.byref(options), C.byref(info)))
            self.process = info.process
            self.release(info.thread)
        finally:
            self.k.DeleteProcThreadAttributeList(attributes)

    def send(self, value):
        payload = C.create_string_buffer(value)
        written = W.DWORD()
        self.ok(self.k.WriteFile(self.input, payload, len(value), C.byref(written), None))
        if written.value != len(value):
            raise OSError("Partial ConPTY input write")

    def key(self, virtual, char=0, modifiers=0, scan=0):
        # ConPTY requests the Win32 input protocol (private mode 9001). It
        # carries the key down flag and the UTF-16 unit separately.
        self.send(f"\x1b[{virtual};{scan};{char};1;{modifiers};1_".encode("ascii"))

    def type(self, text):
        encoded = text.encode("utf-16-le")
        units = (int.from_bytes(encoded[index:index + 2], "little") for index in range(0, len(encoded), 2))
        self.send("".join(f"\x1b[0;0;{unit};1;0;1_" for unit in units).encode("ascii"))

    def read(self):
        buffer = C.create_string_buffer(8192)
        received = W.DWORD()
        while self.k.ReadFile(self.output, buffer, len(buffer), C.byref(received), None) and received.value:
            with self.wakeup:
                self.transcript.extend(buffer.raw[:received.value])
                self.wakeup.notify_all()
        with self.wakeup:
            self.eof = True
            self.wakeup.notify_all()

    def mark(self):
        with self.wakeup:
            return len(self.transcript)

    def wait(self, phrase, start=0, timeout=8):
        needle = phrase.encode("utf-8")
        deadline = perf_counter() + timeout
        with self.wakeup:
            while True:
                output = bytes(self.transcript[start:])
                # ConPTY can express spaces by moving the terminal cursor.
                output = re.sub(rb"\x1b\[(\d*)C", lambda match: b" " * int(match[1] or 1), output)
                output = re.sub(rb"\x1b\[[0-?]*[ -/]*[@-~]", b"", output)
                if needle in output:
                    return perf_counter()
                remaining = deadline - perf_counter()
                if self.eof or remaining <= 0:
                    tail = self.transcript[-1800:].decode("utf-8", errors="replace")
                    raise AssertionError(f"ConPTY did not display {phrase!r}. Last output: {tail!r}")
                self.wakeup.wait(remaining)

    def resize(self, width):
        self.hresult(self.k.ResizePseudoConsole(self.console, Coord(width, 24)))

    def exit(self):
        self.interrupt()
        if self.k.WaitForSingleObject(self.process, 5000) != 0:
            raise AssertionError("CLI did not exit on Ctrl+C while idle.")
        code = W.DWORD()
        self.ok(self.k.GetExitCodeProcess(self.process, C.byref(code)))
        if code.value != 0:
            raise AssertionError(f"CLI exited with code {code.value}.")

    def interrupt(self):
        self.key(0x43, 3, 8, 0x2e)

    def release(self, handle):
        if handle:
            self.k.CloseHandle(handle)

    def close(self):
        if self.process:
            if self.k.WaitForSingleObject(self.process, 0) == 0x102:
                self.k.TerminateProcess(self.process, 1)
                self.k.WaitForSingleObject(self.process, 2000)
            self.release(self.process)
        self.release(self.input)
        if self.console:
            self.k.ClosePseudoConsole(self.console)
        if self.reader:
            self.reader.join(2)
        self.release(self.output)

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.close()


def main():
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("exe", type=lambda value: Path(value).resolve(strict=True))
    args.add_argument("--samples", type=int, default=20)
    args.add_argument("--model", help="Installed Ollama model for live first-chunk and cancellation measurements")
    args.add_argument("--model-samples", type=int, default=8)
    options = args.parse_args()
    if os.name != "nt" or options.samples < 1 or options.model_samples < 1:
        args.error("Use Windows and positive sample counts.")

    samples = []
    timings = {"first_chunk_ms": [], "cancel_ms": []}
    with tempfile.TemporaryDirectory(prefix="open-harness-conpty-") as temp:
        root = Path(temp).resolve()
        workspace = root / "mẫu-cli"
        workspace.mkdir()
        (workspace / "ghi-chú.md").write_text("# Ghi chú tiếng Việt\n", encoding="utf-8")
        for number in range(options.samples):
            width = [80, 120][number % 2]
            with ConPty(options.exe, workspace, root / f"data-{number}", width) as terminal:
                first_frame = terminal.wait("OPEN HARNESS")
                samples.append((first_frame - terminal.started) * 1000)
                terminal.wait("Hỏi về mã")
                if number < 2:
                    marker = terminal.mark()
                    terminal.type("/mode")
                    terminal.key(13, 13)
                    terminal.wait("duyệt chỉnh sửa", marker)
                    terminal.key(0x28)
                    terminal.key(13, 13)
                    terminal.wait("BUILD", marker)
                    marker = terminal.mark()
                    terminal.type("@")
                    terminal.wait("ghi-chú.md", marker)
                    terminal.key(27, 27)
                    marker = terminal.mark()
                    terminal.resize(120 if width == 80 else 80)
                    terminal.wait("OPEN HARNESS", marker)
                terminal.exit()
        if options.model:
            for number in range(options.model_samples):
                timing_file = root / f"timing-{number}.txt"
                with ConPty(options.exe, workspace, root / f"live-{number}", 120, options.model, timing_file) as terminal:
                    terminal.wait("Hỏi về mã")
                    marker = terminal.mark()
                    terminal.type("Count from 1 to 1000, spelling each number out in English on its own line.")
                    terminal.key(13, 13)
                    terminal.wait("Model", marker, timeout=90)
                    terminal.interrupt()
                    terminal.wait("dừng lượt.", marker)
                    terminal.exit()
                current = dict(line.split() for line in timing_file.read_text(encoding="ascii").splitlines())
                for key in timings:
                    timings[key].append(float(current[key]))

    print(f"TUI smoke passed at 80/120 columns. First frame p95: {p95(samples):.1f} ms ({len(samples)} samples).")
    if options.model:
        for label, values in timings.items():
            print(f"{label} p95: {p95(values):.1f} ms ({len(values)} samples).")


def p95(values):
    ordered = sorted(values)
    return ordered[math.ceil(len(ordered) * 0.95) - 1]


if __name__ == "__main__":
    main()

