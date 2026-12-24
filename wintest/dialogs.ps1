# Answers the app's native file dialogs: takes a picture of the desktop, types the path and accepts.
param([string]$Files, [string]$Answer, [string]$Out)
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class W {
  delegate bool P(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(P p, IntPtr l);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  public static List<IntPtr> Dialogs(uint[] pids) { var r = new List<IntPtr>(); EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p);
    if (IsWindowVisible(h) && Array.IndexOf(pids, p) >= 0) { var s = new StringBuilder(64); GetClassName(h, s, 64); if (s.ToString() == "#32770") r.Add(h); } return true; }, IntPtr.Zero); return r; } }
"@
$A = [System.Windows.Automation.AutomationElement]; $scope = [System.Windows.Automation.TreeScope]::Descendants
function ById($root, $id) { $root.FindAll($scope, (New-Object System.Windows.Automation.PropertyCondition($A::AutomationIdProperty, $id))) }
function Shot($name) { $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $bmp = New-Object System.Drawing.Bitmap($b.Width, $b.Height); $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size); $bmp.Save("$Out\$name.png"); $g.Dispose(); $bmp.Dispose() }
"ready"; $n = 0
while ($true) {
  Start-Sleep -Milliseconds 300
  $pids = @(Get-Process -Name 'pyro-studio', 'Pyro Studio' -ErrorAction SilentlyContinue | ForEach-Object { [uint32]$_.Id })
  if (-not $pids) { continue }
  foreach ($h in [W]::Dialogs([uint32[]]$pids)) {
    try {
      Start-Sleep -Milliseconds 900
      $d = $A::FromHandle($h); $n++; $edit = $null; $kind = $null
      foreach ($k in @(@('1001', 'save'), @('1152', 'folder'), @('1148', 'open'))) {
        foreach ($e in (ById $d $k[0])) { if ($e.Current.ControlType.ProgrammaticName -eq 'ControlType.Edit') { $edit = $e; $kind = $k[1]; break } }
        if ($edit) { break }
      }
      if (-not $edit) { "no edit in '$($d.Current.Name)'"; Shot "dialogo-$n-sin-campo"; continue }
      $vp = $edit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern); $suggested = $vp.Current.Value
      $path = $null
      if ($kind -ne 'save' -and (Test-Path -LiteralPath $Answer)) { $path = (Get-Content -LiteralPath $Answer -Raw -Encoding UTF8).Trim() }
      elseif ($kind -eq 'save') { $path = Join-Path $Files $suggested }
      elseif ($kind -eq 'folder') { $path = $Files }
      else { $path = (Get-ChildItem -LiteralPath $Files -File | Sort-Object LastWriteTime | Select-Object -Last 1).FullName }
      "$kind | '$($d.Current.Name)' | suggested '$suggested' | $path"
      Shot "dialogo-$n-$kind"
      $vp.SetValue($path); Start-Sleep -Milliseconds 400
      [void][W]::PostMessage($h, 0x111, [IntPtr]1, [IntPtr]::Zero); Start-Sleep -Milliseconds 1500
    } catch { "dialog error: $_"; Start-Sleep -Milliseconds 500 }
  }
}
