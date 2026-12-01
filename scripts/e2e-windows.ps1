# End-to-end check of the Windows build on a real desktop (CI runner):
# new windows open in the middle slot, Win+Arrow moves them, a title-bar
# drag snaps, Win+Shift+Arrow moves focus, and Settings opens. Screenshots
# land in $Out for review.
#
#   pwsh scripts/e2e-windows.ps1 -Exe target\release\simplewm.exe -Out screenshots

param(
    [Parameter(Mandatory)] [string] $Exe,
    [string] $Out = 'screenshots'
)

$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Path $Out -Force | Out-Null
Add-Type -AssemblyName System.Drawing, System.Windows.Forms

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;

public static class W {
    [StructLayout(LayoutKind.Sequential)]
    public struct RECT { public int Left, Top, Right, Bottom; }

    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT r, int size);
    [DllImport("user32.dll")] static extern bool SystemParametersInfoW(int action, int param, ref RECT r, int flags);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern void keybd_event(byte vk, byte scan, int flags, UIntPtr extra);
    [DllImport("user32.dll")] static extern void mouse_event(int flags, int dx, int dy, int data, UIntPtr extra);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowW(string cls, string title);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr parent, IntPtr after, string cls, string title);
    [DllImport("user32.dll")] public static extern IntPtr SendMessageW(IntPtr h, int msg, IntPtr w, IntPtr l);

    public static RECT Frame(IntPtr h) { RECT r; DwmGetWindowAttribute(h, 9, out r, 16); return r; }
    public static RECT Work() { RECT r = new RECT(); SystemParametersInfoW(0x30, 0, ref r, 0); return r; }

    static void Key(byte vk, bool up) {
        bool ext = vk == 0x25 || vk == 0x27 || vk == 0x5B;
        keybd_event(vk, 0, (up ? 2 : 0) | (ext ? 1 : 0), UIntPtr.Zero);
    }

    // Presses `key` while holding `mods`, like a person would.
    public static void Chord(byte[] mods, byte key) {
        foreach (byte m in mods) { Key(m, false); System.Threading.Thread.Sleep(30); }
        Key(key, false); System.Threading.Thread.Sleep(30); Key(key, true);
        System.Threading.Thread.Sleep(30);
        for (int i = mods.Length - 1; i >= 0; i--) Key(mods[i], true);
    }

    static void MoveTo(int x, int y) {
        int nx = x * 65535 / (GetSystemMetrics(0) - 1), ny = y * 65535 / (GetSystemMetrics(1) - 1);
        mouse_event(0x8001, nx, ny, 0, UIntPtr.Zero); // MOVE | ABSOLUTE
    }

    public static void Down(int x, int y) { MoveTo(x, y); mouse_event(0x0002, 0, 0, 0, UIntPtr.Zero); }
    public static void Up() { mouse_event(0x0004, 0, 0, 0, UIntPtr.Zero); }

    public static void DragStep(int x0, int y0, int x1, int y1, int i, int n) {
        MoveTo(x0 + (x1 - x0) * i / n, y0 + (y1 - y0) * i / n);
    }
}
'@

$VK_LWIN = [byte]0x5B; $VK_SHIFT = [byte]0x10; $VK_LEFT = [byte]0x25; $VK_RIGHT = [byte]0x27
$Settle = 1200 # ms: longer than the default glide plus the settle check

function Shot([string] $name) {
    $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
    $bmp.Save((Join-Path $Out "$name.png"), [System.Drawing.Imaging.ImageFormat]::Png)
    $g.Dispose(); $bmp.Dispose()
}

# The slot rectangle as src/layout.rs computes it (96 DPI, default 2 px gap).
function Slot([string] $slot) {
    $a = [W]::Work(); $gap = 2
    $w = $a.Right - $a.Left
    $q = [math]::Round($w / 4)
    $b1 = $a.Left + $q; $b2 = $a.Right - $q
    switch ($slot) {
        'left' { $x = $a.Left + $gap; $r = $b1 - $gap / 2 }
        'middle' { $x = $b1 + $gap / 2; $r = $b2 - $gap / 2 }
        'right' { $x = $b2 + $gap / 2; $r = $a.Right - $gap }
    }
    @{ Left = $x; Top = $a.Top + $gap; Right = $r; Bottom = $a.Bottom - $gap }
}

$failures = @()
function Expect-Slot([IntPtr] $h, [string] $slot, [string] $step) {
    $f = [W]::Frame($h); $s = Slot $slot
    $ok = [math]::Abs($f.Left - $s.Left) -le 3 -and [math]::Abs($f.Right - $s.Right) -le 3 -and
          [math]::Abs($f.Top - $s.Top) -le 3 -and [math]::Abs($f.Bottom - $s.Bottom) -le 3
    $msg = "{0}: frame ({1},{2})-({3},{4}), {5} slot ({6},{7})-({8},{9})" -f $step, $f.Left, $f.Top, $f.Right, $f.Bottom, $slot, $s.Left, $s.Top, $s.Right, $s.Bottom
    if ($ok) { Write-Host "ok   $msg" } else { Write-Host "FAIL $msg"; $script:failures += $msg }
}

function Expect([bool] $cond, [string] $msg) {
    if ($cond) { Write-Host "ok   $msg" } else { Write-Host "FAIL $msg"; $script:failures += $msg }
}

function Open-Notepad {
    $p = Start-Process notepad -PassThru
    $p.WaitForInputIdle(10000) | Out-Null
    for ($i = 0; $i -lt 50 -and $p.MainWindowHandle -eq 0; $i++) { Start-Sleep -Milliseconds 100; $p.Refresh() }
    Start-Sleep -Milliseconds $Settle
    $p.MainWindowHandle
}

$wa = [W]::Work()
Write-Host ("work area ({0},{1})-({2},{3})" -f $wa.Left, $wa.Top, $wa.Right, $wa.Bottom)

$app = Start-Process -FilePath $Exe -PassThru
Start-Sleep -Seconds 2
Expect (-not $app.HasExited) 'SimpleWM keeps running'

try {
    $n1 = Open-Notepad
    Shot '01-new-window'
    Expect-Slot $n1 'middle' 'new window opens in the middle slot'

    [W]::Chord(@($VK_LWIN), $VK_RIGHT); Start-Sleep -Milliseconds $Settle
    Shot '02-win-right'
    Expect-Slot $n1 'right' 'Win+Right'
    Expect ([W]::GetForegroundWindow() -eq $n1) 'Win+Right leaves Notepad in front (no Start menu)'

    [W]::Chord(@($VK_LWIN), $VK_LEFT); Start-Sleep -Milliseconds $Settle
    [W]::Chord(@($VK_LWIN), $VK_LEFT); Start-Sleep -Milliseconds $Settle
    Shot '03-win-left-twice'
    Expect-Slot $n1 'left' 'Win+Left twice'

    # Drag by the title bar to the right edge of the work area.
    $f = [W]::Frame($n1)
    $x0 = [int](($f.Left + $f.Right) / 2); $y0 = $f.Top + 12
    $x1 = [int]($wa.Right - ($wa.Right - $wa.Left) / 10); $y1 = $y0 + 40
    [W]::Down($x0, $y0); Start-Sleep -Milliseconds 150
    for ($i = 1; $i -le 30; $i++) { [W]::DragStep($x0, $y0, $x1, $y1, $i, 30); Start-Sleep -Milliseconds 20 }
    Start-Sleep -Milliseconds 400
    Shot '04-drag-preview'
    [W]::Up(); Start-Sleep -Milliseconds $Settle
    Shot '05-dropped'
    Expect-Slot $n1 'right' 'drag to the right quarter snaps right'

    $n2 = Open-Notepad
    Expect-Slot $n2 'middle' 'second window opens in the middle slot'
    [W]::Chord(@($VK_LWIN, $VK_SHIFT), $VK_RIGHT); Start-Sleep -Milliseconds 600
    Expect ([W]::GetForegroundWindow() -eq $n1) 'Win+Shift+Right focuses the window on the right'
    [W]::Chord(@($VK_LWIN, $VK_SHIFT), $VK_LEFT); Start-Sleep -Milliseconds 600
    Expect ([W]::GetForegroundWindow() -eq $n2) 'Win+Shift+Left focuses the window on the left'
    Shot '06-focus'

    # A second launch opens Settings in the running instance.
    Start-Process -FilePath $Exe -ArgumentList '--settings' | Out-Null
    Start-Sleep -Seconds 2
    $settings = [W]::FindWindowW('SimpleWM.Settings', $null)
    Expect ($settings -ne [IntPtr]::Zero) 'second launch opens Settings'
    if ($settings -ne [IntPtr]::Zero) {
        $tabs = [W]::FindWindowExW($settings, [IntPtr]::Zero, 'SysTabControl32', $null)
        $names = 'general', 'shortcuts', 'animation'
        for ($i = 0; $i -lt 3; $i++) {
            if ($tabs -ne [IntPtr]::Zero) { [W]::SendMessageW($tabs, 0x1330, [IntPtr]$i, [IntPtr]::Zero) | Out-Null } # TCM_SETCURFOCUS
            Start-Sleep -Milliseconds 700
            Shot ("07-settings-{0}" -f $names[$i])
        }
    }
    $app.Refresh()
    Expect (-not $app.HasExited) 'SimpleWM still running at the end'
} finally {
    Get-Process -Name notepad -ErrorAction SilentlyContinue | Stop-Process -Force
    Stop-Process -Id $app.Id -Force -ErrorAction SilentlyContinue
}

if ($failures.Count -gt 0) {
    Write-Host "`n$($failures.Count) check(s) failed:"; $failures | ForEach-Object { Write-Host "  $_" }
    exit 1
}
Write-Host "`nAll end-to-end checks passed."
