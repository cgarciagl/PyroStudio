### 📦 Included artifacts
- **Windows (x64):** NSIS installer (`.exe`) / MSI / portable executable (`_portable.exe`)
- **macOS (Universal):** native `.dmg` and `.app` package
- **Linux (x64):** `.AppImage` and `.deb`

### ⚠️ First run (binaries without code signing)
- **Windows portable:** requires WebView2 (included in Windows 11 and almost always present on Windows 10).
- **Windows:** if SmartScreen appears, click "More info" → "Run anyway" (or right-click → Properties → Unblock).
- **macOS:** the app is not signed or notarized by Apple. After copying it to Applications, run in Terminal:
  `xattr -cr "/Applications/Pyro Studio.app"`
  (or, after trying to open it, go to System Settings → Privacy & Security → "Open Anyway").
- **Linux (AppImage):** run `chmod +x Pyro*.AppImage` before launching it.

### 🔐 Integrity
Packages and executables are built directly in clean GitHub Actions environments.
