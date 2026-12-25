# The real mouse of Windows: reads "move x y", "down" and "up" from its input, in pixels of the app's page.
param([int]$AppId)
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class M {
  [StructLayout(LayoutKind.Sequential)] public struct Pt { public int X, Y; }
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref Pt p);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool GetCursorPos(out Pt p);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, UIntPtr e);
  [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int t, uint f);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(Pt p);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
}
"@
$h = (Get-Process -Id $AppId).MainWindowHandle
"ready $h"
while ($null -ne ($line = [Console]::In.ReadLine())) {
  $p = $line.Split(' ')
  if ($p[0] -eq 'move') {
    $to = New-Object M+Pt; $to.X = [int]$p[1]; $to.Y = [int]$p[2]
    [void][M]::ClientToScreen($h, [ref]$to)
    # In small steps, as a hand would.
    $at = New-Object M+Pt; [void][M]::GetCursorPos([ref]$at)
    foreach ($i in 1..12) {
      [void][M]::SetCursorPos($at.X + [int](($to.X - $at.X) * $i / 12), $at.Y + [int](($to.Y - $at.Y) * $i / 12))
      [M]::mouse_event(1, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 12
    }
    $now = New-Object M+Pt; [void][M]::GetCursorPos([ref]$now); $owner = [uint32]0
    [void][M]::GetWindowThreadProcessId([M]::WindowFromPoint($now), [ref]$owner)
    "moved to $($now.X),$($now.Y) over $((Get-Process -Id $owner).ProcessName)"
  } elseif ($p[0] -eq 'front') {
    foreach ($z in -1, -2) { [void][M]::SetWindowPos($h, [IntPtr]$z, 0, 0, 0, 0, 0x13) }
    "front"
  } else {
    [M]::mouse_event($(if ($p[0] -eq 'down') { 2 } else { 4 }), 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 40
    $p[0]
  }
}
