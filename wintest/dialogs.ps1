# Answers the app's native file dialogs: takes a picture of the desktop, types the path and accepts.
param([string]$Files, [string]$Answer, [string]$Out)
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class W {
  delegate bool P(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(P p, IntPtr l);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint p);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr h, P p, IntPtr l);
  [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr h);
  [DllImport("user32.dll")] static extern IntPtr GetParent(IntPtr h);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, StringBuilder l);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, string l);
  static string Class(IntPtr h) { var s = new StringBuilder(64); GetClassName(h, s, 64); return s.ToString(); }
  public static string Text(IntPtr h) { var s = new StringBuilder(1024); SendMessage(h, 0x0D, (IntPtr)1024, s); return s.ToString(); }
  [DllImport("user32.dll")] static extern IntPtr SendMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
  // Typed key by key: the dialog ignores a text that is only set.
  public static void SetText(IntPtr h, string t) { SendMessage(h, 0xB1, IntPtr.Zero, (IntPtr)(-1)); foreach (var c in t) SendMessage(h, 0x102, (IntPtr)c, (IntPtr)1); }
  static List<IntPtr> Children(IntPtr h) { var r = new List<IntPtr>(); EnumChildWindows(h, (c, l) => { r.Add(c); return true; }, IntPtr.Zero); return r; }
  public static string Describe(IntPtr h) { var s = ""; foreach (var c in Children(h)) if (IsWindowVisible(c)) s += Class(c) + "#" + GetDlgCtrlID(c) + " "; return s; }
  // The file name box: an Edit whose own id, or that of a combo around it, is the known one.
  public static Tuple<IntPtr, int> NameField(IntPtr h) { foreach (var c in Children(h)) { if (Class(c) != "Edit" || !IsWindowVisible(c)) continue; var p = c;
    for (int i = 0; i < 4 && p != IntPtr.Zero && p != h; i++) { int id = GetDlgCtrlID(p); if (id == 1001 || id == 1148 || id == 1152) return Tuple.Create(c, id); p = GetParent(p); } } return null; }
  // Clicks the default button, as a person would; the folder picker does not answer to IDOK.
  public static void Accept(IntPtr h) { foreach (var c in Children(h)) if (Class(c) == "Button" && GetDlgCtrlID(c) == 1) { PostMessage(c, 0xF5, IntPtr.Zero, IntPtr.Zero); return; } PostMessage(h, 0x111, (IntPtr)1, IntPtr.Zero); }
  public static List<IntPtr> Dialogs(uint[] pids) { var r = new List<IntPtr>(); EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p);
    if (IsWindowVisible(h) && Array.IndexOf(pids, p) >= 0) { var s = new StringBuilder(64); GetClassName(h, s, 64); if (s.ToString() == "#32770") r.Add(h); } return true; }, IntPtr.Zero); return r; } }
"@
function Shot($name) { $b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $bmp = New-Object System.Drawing.Bitmap($b.Width, $b.Height); $g = [System.Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size); $bmp.Save("$Out\$name.png"); $g.Dispose(); $bmp.Dispose() }
"ready"; $n = 0
while ($true) {
  Start-Sleep -Milliseconds 300
  $pids = @(Get-Process -Name 'pyro-studio', 'Pyro Studio' -ErrorAction SilentlyContinue | ForEach-Object { [uint32]$_.Id })
  if (-not $pids) { continue }
  foreach ($h in [W]::Dialogs([uint32[]]$pids)) {
    try {
      Start-Sleep -Milliseconds 900
      $n++; $title = [W]::Text($h); $f = [W]::NameField($h)
      if (-not $f) { "no edit in '$title' : $([W]::Describe($h))"; Shot "dialogo-$n-sin-campo"; Start-Sleep 5; continue }
      $edit = $f.Item1; $kind = @{ 1001 = 'save'; 1152 = 'folder'; 1148 = 'open' }[$f.Item2]; $suggested = [W]::Text($edit)
      $path = $null
      if ($kind -ne 'save' -and (Test-Path -LiteralPath $Answer)) { $path = (Get-Content -LiteralPath $Answer -Raw -Encoding UTF8).Trim() }
      elseif ($kind -eq 'save') { $path = Join-Path $Files $suggested }
      elseif ($kind -eq 'folder') { $path = $Files }
      else { $path = (Get-ChildItem -LiteralPath $Files -File | Sort-Object LastWriteTime | Select-Object -Last 1).FullName }
      "$kind | '$title' | suggested '$suggested' | $path"
      Shot "dialogo-$n-$kind"
      [W]::SetText($edit, $path); Start-Sleep -Milliseconds 500; if ([W]::Text($edit) -ne $path) { "  typed: '$([W]::Text($edit))'" }; if ($n -le 12) { Shot "dialogo-$n-$kind-escrito" }
      [W]::Accept($h); Start-Sleep -Milliseconds 1500
    } catch { "dialog error: $_"; Start-Sleep -Milliseconds 500 }
  }
}
