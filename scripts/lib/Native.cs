// Win32 helpers for the Liminal test and measurement scripts.
// Loaded with Add-Type -Path; kept C# 5 compatible so it also compiles under
// Windows PowerShell 5.1 (the only PowerShell inside Windows Sandbox).
//
// Process metrics come from NtQuerySystemInformation(SystemProcessInformation):
// one locale-independent snapshot with private working set, cycle time, CPU
// times, handles, threads and per-thread context switches for every process
// (performance-counter names are localized on non-English Windows).
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

namespace Liminal
{
    public class ProcInfo
    {
        public int Pid;
        public int ParentPid;
        public int SessionId;
        public string Name;
        public int Threads;
        public int Handles;
        public long PrivateWorkingSet;   // bytes (WorkingSetPrivateSize)
        public long WorkingSet;          // bytes
        public long PeakWorkingSet;      // bytes
        public long PrivateBytes;        // bytes (PagefileUsage = private commit)
        public long VirtualSize;         // bytes
        public long CycleTime;           // CPU cycles, all threads
        public long UserTime100ns;
        public long KernelTime100ns;
        public long ContextSwitches;     // sum over current threads
        public Dictionary<long, long> ThreadSwitches = new Dictionary<long, long>(); // tid -> switches
        public long PageFaults;
        public long CreateTime;          // FILETIME
        public int GdiObjects = -1;      // -1 = not accessible
        public int UserObjects = -1;
    }

    public static class Native
    {
        // ------------------------------------------------------------ processes
        [DllImport("ntdll.dll")]
        static extern int NtQuerySystemInformation(int cls, IntPtr buf, int len, out int retLen);

        [DllImport("kernel32.dll", SetLastError = true)]
        static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
        [DllImport("kernel32.dll")]
        static extern bool CloseHandle(IntPtr h);
        [DllImport("user32.dll")]
        static extern int GetGuiResources(IntPtr process, int flags);
        [DllImport("kernel32.dll")]
        public static extern int GetCurrentProcessId();
        [DllImport("kernel32.dll")]
        static extern bool ProcessIdToSessionId(int pid, out int session);

        const uint PROCESS_QUERY_LIMITED_INFORMATION = 0x1000;

        public static int CurrentSession()
        {
            int s;
            ProcessIdToSessionId(GetCurrentProcessId(), out s);
            return s;
        }

        public static List<ProcInfo> Processes(bool withGui)
        {
            int size = 1 << 20;
            IntPtr buf = IntPtr.Zero;
            int ret;
            for (;;)
            {
                buf = Marshal.AllocHGlobal(size);
                int st = NtQuerySystemInformation(5, buf, size, out ret);
                if (st == 0) break;
                Marshal.FreeHGlobal(buf);
                buf = IntPtr.Zero;
                if (st != unchecked((int)0xC0000004)) throw new Exception("NtQuerySystemInformation 0x" + st.ToString("X"));
                size = Math.Max(size * 2, ret + 65536);
            }
            var list = new List<ProcInfo>();
            try
            {
                long off = 0;
                for (;;)
                {
                    IntPtr p = new IntPtr(buf.ToInt64() + off);
                    int next = Marshal.ReadInt32(p, 0x00);
                    var pi = new ProcInfo();
                    pi.Threads = Marshal.ReadInt32(p, 0x04);
                    pi.PrivateWorkingSet = Marshal.ReadInt64(p, 0x08);
                    pi.CycleTime = Marshal.ReadInt64(p, 0x18);
                    pi.CreateTime = Marshal.ReadInt64(p, 0x20);
                    pi.UserTime100ns = Marshal.ReadInt64(p, 0x28);
                    pi.KernelTime100ns = Marshal.ReadInt64(p, 0x30);
                    int nameLen = Marshal.ReadInt16(p, 0x38);
                    IntPtr namePtr = Marshal.ReadIntPtr(p, 0x40);
                    pi.Name = namePtr == IntPtr.Zero ? "System Idle Process" : Marshal.PtrToStringUni(namePtr, nameLen / 2);
                    pi.Pid = (int)Marshal.ReadInt64(p, 0x50);
                    pi.ParentPid = (int)Marshal.ReadInt64(p, 0x58);
                    pi.Handles = Marshal.ReadInt32(p, 0x60);
                    pi.SessionId = Marshal.ReadInt32(p, 0x64);
                    pi.VirtualSize = Marshal.ReadInt64(p, 0x78);
                    pi.PageFaults = Marshal.ReadInt32(p, 0x80);
                    pi.PeakWorkingSet = Marshal.ReadInt64(p, 0x88);
                    pi.WorkingSet = Marshal.ReadInt64(p, 0x90);
                    pi.PrivateBytes = Marshal.ReadInt64(p, 0xB8);
                    long cs = 0;
                    for (int t = 0; t < pi.Threads; t++)
                    {
                        // SYSTEM_THREAD_INFORMATION is 0x50 bytes; ContextSwitches at 0x40,
                        // ClientId.UniqueThread at 0x30.
                        long sw = (uint)Marshal.ReadInt32(p, 0x100 + t * 0x50 + 0x40);
                        long tid = Marshal.ReadInt64(p, 0x100 + t * 0x50 + 0x30);
                        cs += sw;
                        pi.ThreadSwitches[tid] = sw;
                    }
                    pi.ContextSwitches = cs;
                    if (withGui && pi.Pid != 0)
                    {
                        IntPtr h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pi.Pid);
                        if (h != IntPtr.Zero)
                        {
                            pi.GdiObjects = GetGuiResources(h, 0);
                            pi.UserObjects = GetGuiResources(h, 1);
                            CloseHandle(h);
                        }
                    }
                    list.Add(pi);
                    if (next == 0) break;
                    off += next;
                }
            }
            finally
            {
                Marshal.FreeHGlobal(buf);
            }
            return list;
        }

        /// Per-thread rows of one process: thread id, context switches,
        /// state, wait reason, start address (hex), kernel+user time (100 ns).
        public static List<long[]> Threads(int pid)
        {
            int size = 1 << 20; IntPtr buf; int ret;
            for (;;)
            {
                buf = Marshal.AllocHGlobal(size);
                int st = NtQuerySystemInformation(5, buf, size, out ret);
                if (st == 0) break;
                Marshal.FreeHGlobal(buf);
                if (st != unchecked((int)0xC0000004)) throw new Exception("NtQuerySystemInformation 0x" + st.ToString("X"));
                size = Math.Max(size * 2, ret + 65536);
            }
            var rows = new List<long[]>();
            try
            {
                long off = 0;
                for (;;)
                {
                    IntPtr p = new IntPtr(buf.ToInt64() + off);
                    int next = Marshal.ReadInt32(p, 0);
                    if ((int)Marshal.ReadInt64(p, 0x50) == pid)
                    {
                        int n = Marshal.ReadInt32(p, 4);
                        for (int t = 0; t < n; t++)
                        {
                            int b = 0x100 + t * 0x50;
                            rows.Add(new long[] {
                                Marshal.ReadInt64(p, b + 0x30),            // ClientId.UniqueThread
                                (uint)Marshal.ReadInt32(p, b + 0x40),      // ContextSwitches
                                Marshal.ReadInt32(p, b + 0x44),            // ThreadState
                                Marshal.ReadInt32(p, b + 0x48),            // WaitReason
                                Marshal.ReadInt64(p, b + 0x20),            // StartAddress
                                Marshal.ReadInt64(p, b) + Marshal.ReadInt64(p, b + 8) });
                        }
                        break;
                    }
                    if (next == 0) break;
                    off += next;
                }
            }
            finally { Marshal.FreeHGlobal(buf); }
            return rows;
        }

        /// Context switches between two snapshots of one process, per thread:
        /// threads that exited are ignored, new threads count from zero.
        public static long SwitchDelta(ProcInfo before, ProcInfo after)
        {
            long d = 0;
            foreach (var kv in after.ThreadSwitches)
            {
                long old;
                d += before.ThreadSwitches.TryGetValue(kv.Key, out old) ? Math.Max(0, kv.Value - old) : kv.Value;
            }
            return d;
        }

        // ------------------------------------------------------------ system memory
        [StructLayout(LayoutKind.Sequential)]
        public struct PERFORMANCE_INFORMATION
        {
            public int cb;
            public IntPtr CommitTotal, CommitLimit, CommitPeak, PhysicalTotal, PhysicalAvailable,
                SystemCache, KernelTotal, KernelPaged, KernelNonpaged, PageSize;
            public int HandleCount, ProcessCount, ThreadCount;
        }
        [DllImport("psapi.dll")]
        static extern bool GetPerformanceInfo(out PERFORMANCE_INFORMATION pi, int cb);

        /// Values in bytes (pages converted).
        public static Dictionary<string, long> SystemMemory()
        {
            PERFORMANCE_INFORMATION pi;
            GetPerformanceInfo(out pi, Marshal.SizeOf(typeof(PERFORMANCE_INFORMATION)));
            long page = pi.PageSize.ToInt64();
            var d = new Dictionary<string, long>();
            d["CommitTotal"] = pi.CommitTotal.ToInt64() * page;
            d["CommitLimit"] = pi.CommitLimit.ToInt64() * page;
            d["PhysicalTotal"] = pi.PhysicalTotal.ToInt64() * page;
            d["PhysicalAvailable"] = pi.PhysicalAvailable.ToInt64() * page;
            d["SystemCache"] = pi.SystemCache.ToInt64() * page;
            d["KernelPaged"] = pi.KernelPaged.ToInt64() * page;
            d["KernelNonpaged"] = pi.KernelNonpaged.ToInt64() * page;
            d["Handles"] = pi.HandleCount;
            d["Processes"] = pi.ProcessCount;
            d["Threads"] = pi.ThreadCount;
            return d;
        }

        // ------------------------------------------------------------ windows
        public delegate bool EnumProc(IntPtr hwnd, IntPtr lp);
        [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr lp);
        [DllImport("user32.dll")] public static extern int GetWindowThreadProcessId(IntPtr h, out int pid);
        [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr h);
        [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
        [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
        [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
        [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
        [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
        [DllImport("user32.dll")] public static extern IntPtr GetWindow(IntPtr h, int cmd);
        [DllImport("user32.dll")] public static extern IntPtr GetShellWindow();
        [DllImport("user32.dll", EntryPoint = "GetTaskmanWindow")] static extern IntPtr GetTaskmanWindowRaw();
        // Undocumented export: the window that receives the Windows key
        // (SetTaskmanWindow). Zero if the export is missing.
        public static IntPtr TaskmanWindow() { try { return GetTaskmanWindowRaw(); } catch (EntryPointNotFoundException) { return IntPtr.Zero; } }
        [DllImport("user32.dll")] public static extern IntPtr GetDesktopWindow();
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, StringBuilder sb, int n);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder sb, int n);
        [DllImport("user32.dll")] public static extern bool PostMessageW(IntPtr h, uint msg, IntPtr wp, IntPtr lp);
        [DllImport("user32.dll")] public static extern IntPtr GetWindowLongPtrW(IntPtr h, int idx);
        [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int cx, int cy, uint flags);
        [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int hgt, bool repaint);
        [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);

        [StructLayout(LayoutKind.Sequential)]
        public struct RECT { public int Left, Top, Right, Bottom; }
        [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
        [DllImport("user32.dll")] static extern bool SystemParametersInfoW(uint action, uint p, ref RECT r, uint ini);

        public static RECT WindowRect(IntPtr h) { RECT r; GetWindowRect(h, out r); return r; }

        /// FindWindow by class only (PowerShell would pass $null as "" for the title).
        public static IntPtr FindClass(string cls) { return FindWindowW(cls, null); }

        public static RECT WorkArea()
        {
            RECT r = new RECT();
            SystemParametersInfoW(0x30 /* SPI_GETWORKAREA */, 0, ref r, 0);
            return r;
        }

        public static string ClassOf(IntPtr h)
        {
            var sb = new StringBuilder(256);
            GetClassNameW(h, sb, sb.Capacity);
            return sb.ToString();
        }

        public static string TitleOf(IntPtr h)
        {
            var sb = new StringBuilder(512);
            GetWindowTextW(h, sb, sb.Capacity);
            return sb.ToString();
        }

        public static int PidOf(IntPtr h)
        {
            int pid;
            GetWindowThreadProcessId(h, out pid);
            return pid;
        }

        public static long ExStyle(IntPtr h) { return GetWindowLongPtrW(h, -20).ToInt64(); }

        [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int attr, out int value, int size);
        /// DWMWA_CLOAKED (14): UWP frames and windows on other virtual desktops are cloaked.
        public static bool IsCloaked(IntPtr h)
        {
            int v;
            return DwmGetWindowAttribute(h, 14, out v, 4) == 0 && v != 0;
        }

        [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr ctx);
        /// Per-monitor-v2 awareness so window coordinates are physical pixels,
        /// like Liminal's own (must run before this process creates windows).
        public static bool MakeDpiAware() { return SetProcessDpiAwarenessContext(new IntPtr(-4)); }

        public static List<IntPtr> TopLevelWindows()
        {
            var l = new List<IntPtr>();
            EnumWindows(delegate (IntPtr h, IntPtr lp) { l.Add(h); return true; }, IntPtr.Zero);
            return l;
        }

        /// Visible top-level windows of a class (for finding a test app's window).
        public static List<IntPtr> VisibleWindowsOfClass(string cls)
        {
            var l = new List<IntPtr>();
            foreach (var h in TopLevelWindows())
                if (IsWindowVisible(h) && ClassOf(h) == cls) l.Add(h);
            return l;
        }

        /// Position of `h` in the top-level z-order (0 = topmost); -1 if absent.
        public static int ZIndex(IntPtr h)
        {
            var l = TopLevelWindows();
            return l.IndexOf(h);
        }

        // ------------------------------------------------------------ display
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        public struct DEVMODE
        {
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmDeviceName;
            public short dmSpecVersion, dmDriverVersion, dmSize, dmDriverExtra;
            public int dmFields;
            public int dmPositionX, dmPositionY, dmDisplayOrientation, dmDisplayFixedOutput;
            public short dmColor, dmDuplex, dmYResolution, dmTTOption, dmCollate;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 32)] public string dmFormName;
            public short dmLogPixels;
            public int dmBitsPerPel, dmPelsWidth, dmPelsHeight, dmDisplayFlags, dmDisplayFrequency;
            public int dmICMMethod, dmICMIntent, dmMediaType, dmDitherType, dmReserved1, dmReserved2, dmPanningWidth, dmPanningHeight;
        }
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern bool EnumDisplaySettingsW(string dev, int mode, ref DEVMODE dm);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int ChangeDisplaySettingsW(ref DEVMODE dm, int flags);

        /// Current primary display mode as {width, height}.
        public static int[] DisplayMode()
        {
            var dm = new DEVMODE(); dm.dmSize = (short)Marshal.SizeOf(typeof(DEVMODE));
            EnumDisplaySettingsW(null, -1, ref dm);
            return new int[] { dm.dmPelsWidth, dm.dmPelsHeight };
        }

        /// Changes the primary display resolution for this session only
        /// (flags 0 = not written to the registry). Returns DISP_CHANGE_* (0 = ok).
        public static int SetDisplayMode(int w, int h)
        {
            var dm = new DEVMODE(); dm.dmSize = (short)Marshal.SizeOf(typeof(DEVMODE));
            EnumDisplaySettingsW(null, -1, ref dm);
            dm.dmPelsWidth = w; dm.dmPelsHeight = h; dm.dmFields = 0x80000 | 0x100000;
            return ChangeDisplaySettingsW(ref dm, 0);
        }

        // ------------------------------------------------------------ input
        [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
        [DllImport("user32.dll")] static extern void mouse_event(uint flags, int dx, int dy, uint data, UIntPtr extra);

        /// Left (or right) click at screen coordinates (physical pixels).
        public static void Click(int x, int y, bool right)
        {
            SetCursorPos(x, y);
            System.Threading.Thread.Sleep(50);
            mouse_event(right ? 0x0008u : 0x0002u, 0, 0, 0, UIntPtr.Zero);
            mouse_event(right ? 0x0010u : 0x0004u, 0, 0, 0, UIntPtr.Zero);
        }

        /// Presses and releases a key combination (virtual-key codes, in order).
        public static void Chord(params byte[] vks)
        {
            foreach (var k in vks) keybd_event(k, 0, 0, UIntPtr.Zero);
            for (int i = vks.Length - 1; i >= 0; i--) keybd_event(vks[i], 0, 2 /* KEYUP */, UIntPtr.Zero);
        }
    }
}
