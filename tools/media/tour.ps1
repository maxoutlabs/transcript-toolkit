# Records the app going through its main pages on the demo in D:\demo, one frame per step, for the README's
# recording. Messages go only to the app's own windows; the real mouse is not moved.
param([string]$Exe, [string]$Demo = "D:\demo", [string]$OutDir)

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class WinV {
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [DllImport("user32.dll")] public static extern IntPtr PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, EntryPoint = "SendMessageW")] public static extern IntPtr SendText(IntPtr h, uint msg, IntPtr w, string l);
    [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr h, int id);
    [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
    [DllImport("user32.dll")] public static extern int GetDpiForWindow(IntPtr h);
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("kernel32.dll")] public static extern IntPtr OpenProcess(uint access, bool inherit, uint pid);
    [DllImport("kernel32.dll")] public static extern IntPtr VirtualAllocEx(IntPtr p, IntPtr addr, UIntPtr size, uint type, uint protect);
    [DllImport("kernel32.dll")] public static extern bool WriteProcessMemory(IntPtr p, IntPtr addr, byte[] buf, UIntPtr size, out UIntPtr written);
    [DllImport("kernel32.dll")] public static extern bool VirtualFreeEx(IntPtr p, IntPtr addr, UIntPtr size, uint type);
    [DllImport("kernel32.dll")] public static extern bool CloseHandle(IntPtr h);
    public static void SelectRow(IntPtr list, int row) {
        uint pid; GetWindowThreadProcessId(list, out pid);
        IntPtr proc = OpenProcess(0x0038, false, pid);
        byte[] item = new byte[96];
        BitConverter.GetBytes(3).CopyTo(item, 12);
        BitConverter.GetBytes(3).CopyTo(item, 16);
        IntPtr mem = VirtualAllocEx(proc, IntPtr.Zero, (UIntPtr)96, 0x3000, 0x04);
        UIntPtr n; WriteProcessMemory(proc, mem, item, (UIntPtr)96, out n);
        SendMessage(list, 0x102B, (IntPtr)row, mem);
        SendMessage(list, 0x1013, (IntPtr)row, IntPtr.Zero);
        VirtualFreeEx(proc, mem, UIntPtr.Zero, 0x8000);
        CloseHandle(proc);
    }
}
"@
[WinV]::SetProcessDPIAware() | Out-Null
$data = Join-Path $Demo "data-rec"
Remove-Item -Recurse -Force $data, $OutDir -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $data, $OutDir | Out-Null
Copy-Item -Recurse (Join-Path $Demo "data\*") $data
$env:TTK_HOME = Join-Path $Demo "home"; $env:TTK_DATA = $data; $env:TTK_NOW = "2026-11-15T12:00:00Z"; $env:TTK_TZ_MINUTES = "0"
Remove-Item Env:CLAUDE_CONFIG_DIR, Env:CODEX_HOME -ErrorAction SilentlyContinue
"tab=1`n" | Set-Content -NoNewline (Join-Path $data "settings.txt")

$script:n = 0
function Snap($h) {
    $r = New-Object WinV+RECT
    [WinV]::GetWindowRect($h, [ref]$r) | Out-Null
    $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $dc = $g.GetHdc()
    [WinV]::PrintWindow($h, $dc, 2) | Out-Null
    $g.ReleaseHdc($dc)
    $script:n++
    $bmp.Save((Join-Path $OutDir ("f{0:D2}.png" -f $script:n)), [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
}
function Click($h, $id) { [WinV]::PostMessage([WinV]::GetDlgItem($h, $id), 0x00F5, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null; Start-Sleep -Milliseconds 900 }
function Tab($h, $x) {
    $tab = [WinV]::GetDlgItem($h, 100); $at = [IntPtr]((13 -shl 16) -bor $x)
    [WinV]::PostMessage($tab, 0x0201, [IntPtr]1, $at) | Out-Null; [WinV]::PostMessage($tab, 0x0202, [IntPtr]::Zero, $at) | Out-Null
    Start-Sleep -Milliseconds 1200
}

$p = Start-Process -FilePath $Exe -PassThru
$deadline = (Get-Date).AddSeconds(15)
while ($p.MainWindowHandle -eq 0 -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 100; $p.Refresh() }
Start-Sleep -Seconds 4
$h = $p.MainWindowHandle
Snap $h                                   # the first page: the account of this PC
Click $h 140; Start-Sleep -Milliseconds 800
Snap $h                                   # Chats
[WinV]::SelectRow([WinV]::GetDlgItem($h, 130), 0); Start-Sleep -Milliseconds 1200
Snap $h                                   # the CSV chat
for ($i = 0; $i -lt 3; $i++) { Click $h 161; Snap $h }   # prompt by prompt, to the compaction
# A day in the grid: Friday 13 November, two chats.
$grid = [WinV]::GetDlgItem($h, 155)
$dpi = [WinV]::GetDpiForWindow($h); $step = [math]::Floor(9 * $dpi / 96)
$rc = New-Object WinV+RECT; [WinV]::GetWindowRect($grid, [ref]$rc) | Out-Null
$weeks = [math]::Min(53, [math]::Floor((($rc.R - $rc.L) - [math]::Floor(86 * $dpi / 96)) / $step))
$at = [IntPtr]((((4 * $step) + 2) -shl 16) -bor ((($weeks - 1) * $step) + 2))
[WinV]::PostMessage($grid, 0x0202, [IntPtr]::Zero, $at) | Out-Null; Start-Sleep -Milliseconds 1200
Snap $h
[WinV]::PostMessage($grid, 0x0202, [IntPtr]::Zero, $at) | Out-Null; Start-Sleep -Milliseconds 800
Tab $h 70                                 # Files: cli.py, written by Gemini CLI, changed by Copilot CLI
[WinV]::SendText([WinV]::GetDlgItem($h, 121), 0x000C, [IntPtr]::Zero, "cli.py") | Out-Null; Start-Sleep -Milliseconds 900
[WinV]::SelectRow([WinV]::GetDlgItem($h, 120), 0); Start-Sleep -Milliseconds 900
[WinV]::SelectRow([WinV]::GetDlgItem($h, 123), 0); Start-Sleep -Milliseconds 900
Snap $h
Tab $h 135                                # Recover
[WinV]::SelectRow([WinV]::GetDlgItem($h, 110), 1); Start-Sleep -Milliseconds 1200
Snap $h
Tab $h 202                                # Search: every prompt typed
Click $h 176; Start-Sleep -Milliseconds 900
[WinV]::SelectRow([WinV]::GetDlgItem($h, 173), 2); Start-Sleep -Milliseconds 1200
Snap $h
$p.Refresh()
if (-not $p.HasExited) { $null = $p.CloseMainWindow(); if (-not $p.WaitForExit(3000)) { $p | Stop-Process -Force } }
Write-Output "$script:n frames"
