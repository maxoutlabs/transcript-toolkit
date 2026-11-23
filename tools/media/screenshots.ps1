# Captures the README's screenshots from the made-up demo in D:\demo. Messages go only to the app's own windows.
param([string]$Exe, [string]$Demo = "D:\demo", [string]$OutDir, [string]$Only = "", [int]$Clicks = 1, [int]$Line = 9)

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class WinT {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")] public static extern IntPtr SendText(IntPtr h, uint msg, IntPtr w, string l);
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr h, int id);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("kernel32.dll")] public static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll")] public static extern IntPtr VirtualAllocEx(IntPtr p, IntPtr addr, UIntPtr size, uint type, uint protect);
    [DllImport("kernel32.dll")] public static extern bool WriteProcessMemory(IntPtr p, IntPtr addr, byte[] buf, UIntPtr size, out UIntPtr written);
    [DllImport("kernel32.dll")] public static extern bool VirtualFreeEx(IntPtr p, IntPtr addr, UIntPtr size, uint type);
    [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
    public static bool SelectRow(IntPtr list, int row) {
        uint pid; GetWindowThreadProcessId(list, out pid);
        IntPtr proc = OpenProcess(0x0038, false, pid);
        if (proc == IntPtr.Zero) return false;
        byte[] item = new byte[96];
        BitConverter.GetBytes(3).CopyTo(item, 12);
        BitConverter.GetBytes(3).CopyTo(item, 16);
        IntPtr mem = VirtualAllocEx(proc, IntPtr.Zero, (UIntPtr)96, 0x3000, 0x04);
        UIntPtr n; WriteProcessMemory(proc, mem, item, (UIntPtr)96, out n);
        IntPtr ok = SendMessage(list, 0x102B, (IntPtr)row, mem);
        SendMessage(list, 0x1013, (IntPtr)row, IntPtr.Zero);
        VirtualFreeEx(proc, mem, UIntPtr.Zero, 0x8000);
        CloseHandle(proc);
        return ok != IntPtr.Zero;
    }
}
"@
[WinT]::SetProcessDPIAware() | Out-Null
New-Item -ItemType Directory -Force $OutDir | Out-Null
$data = Join-Path $Demo "data"
$env:TTK_HOME = Join-Path $Demo "home"
$env:TTK_DATA = $data
$env:TTK_NOW = "2026-11-15T12:00:00Z"
Remove-Item Env:CLAUDE_CONFIG_DIR -ErrorAction SilentlyContinue
Remove-Item Env:CODEX_HOME -ErrorAction SilentlyContinue

function Snap($h, $name) {
    $r = New-Object WinT+RECT
    [WinT]::GetWindowRect($h, [ref]$r) | Out-Null
    $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $dc = $g.GetHdc()
    [WinT]::PrintWindow($h, $dc, 2) | Out-Null
    $g.ReleaseHdc($dc)
    $path = Join-Path $OutDir $name
    $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
    Write-Output "saved $path"
}

function Open($settings) {
    $settings | Set-Content -NoNewline (Join-Path $data "settings.txt")
    $p = Start-Process -FilePath $Exe -PassThru
    $deadline = (Get-Date).AddSeconds(15)
    while ($p.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 100; $p.Refresh() }
    Start-Sleep -Milliseconds 2200
    $p.Refresh()
    return $p
}

function Close($p) {
    $p.Refresh()
    if (-not $p.HasExited) {
        [WinT]::PostMessage($p.MainWindowHandle, 0x0010, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
        if (-not $p.WaitForExit(3000)) { $p | Stop-Process -Force }
    }
}

function Click($h, $id) { [WinT]::PostMessage([WinT]::GetDlgItem($h, $id), 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null; Start-Sleep -Milliseconds 600 }

New-Item -ItemType Directory -Force $data | Out-Null

function Want($n) { return ($Only -eq "") -or ($Only -eq $n) }

# 1. First run: the account of what is on this PC.
if (Want "intro") {
$p = Open "tab=1`n"
Snap $p.MainWindowHandle "intro.png"
Close $p
}

# 2. Chats: the CSV chat, from its second prompt (rewound, typed while working, compaction).
if (Want "chats") {
$p = Open "intro=1`ntab=1`n"
$h = $p.MainWindowHandle
[WinT]::SelectRow([WinT]::GetDlgItem($h, 130), 0) | Out-Null
Start-Sleep -Milliseconds 900
for ($i = 0; $i -lt $Clicks; $i++) { Click $h 161 }
Snap $h "chats.png"
Close $p
}

# 2a. A tool call's output, opened on its own by a double-click on the call.
if (Want "toolcall") {
$p = Open "intro=1`ntab=1`n"
$h = $p.MainWindowHandle
[WinT]::SelectRow([WinT]::GetDlgItem($h, 130), 0) | Out-Null
Start-Sleep -Milliseconds 1200
Click $h 161
$view = [WinT]::GetDlgItem($h, 138)
$at = [IntPtr]((($Line * 18 + 9) -shl 16) -bor 120)
[WinT]::PostMessage($view, 0x0201, [IntPtr]1, $at) | Out-Null
[WinT]::PostMessage($view, 0x0202, [IntPtr]::Zero, $at) | Out-Null
[WinT]::PostMessage($view, 0x0203, [IntPtr]1, $at) | Out-Null
[WinT]::PostMessage($view, 0x0202, [IntPtr]::Zero, $at) | Out-Null
Start-Sleep -Milliseconds 1200
Snap $h "toolcall.png"
Close $p
}

# 2b. Settings.
if (Want "settings") {
$p = Open "intro=1`ntab=5`n"
Start-Sleep -Seconds 4
Snap $p.MainWindowHandle "settings.png"
Close $p
}
if ($Only -ne "") { return }

# 3. Recover: a file that is gone, with its last version.
$p = Open "intro=1`ntab=3`n"
$h = $p.MainWindowHandle
[WinT]::SelectRow([WinT]::GetDlgItem($h, 110), 1) | Out-Null
Start-Sleep -Milliseconds 900
Snap $h "recover.png"
Close $p

# 4. Files: cli.py, written by Gemini CLI and changed by Copilot CLI.
$p = Open "intro=1`ntab=2`n"
$h = $p.MainWindowHandle
[WinT]::SendText([WinT]::GetDlgItem($h, 121), 0x000C, [IntPtr]::Zero, "cli.py") | Out-Null
Start-Sleep -Milliseconds 900
[WinT]::SelectRow([WinT]::GetDlgItem($h, 120), 0) | Out-Null
Start-Sleep -Milliseconds 900
[WinT]::SelectRow([WinT]::GetDlgItem($h, 123), 0) | Out-Null
Start-Sleep -Milliseconds 900
Snap $h "files.png"
Close $p

# 5. Search: every prompt typed, in every agent.
$p = Open "intro=1`ntab=4`n"
$h = $p.MainWindowHandle
Click $h 176
Start-Sleep -Milliseconds 900
[WinT]::SelectRow([WinT]::GetDlgItem($h, 173), 2) | Out-Null
Start-Sleep -Milliseconds 900
Snap $h "search.png"
Close $p
