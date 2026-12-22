# Publicar PyroStudio en winget

Con esto se instala en Windows con `winget install cgarciagl.PyroStudio`.
Todavía **no se ha enviado nada** a winget: el primer envío se hace cuando la 2.0
esté publicada en GitHub.

## Cada versión

1. Con la release ya pública (no en borrador), generar los manifiestos:

   ```bash
   node scripts/winget-manifest.mjs v2.0.0
   ```

   El script descarga el instalador `_x64-setup.exe`, calcula su SHA-256 y escribe
   tres archivos en `dist-winget/manifests/c/cgarciagl/PyroStudio/2.0.0/`.

2. Probarlos en Windows (la segunda línea pide una terminal de administrador):

   ```powershell
   $m = "dist-winget\manifests\c\cgarciagl\PyroStudio\2.0.0"
   winget settings --enable LocalManifestFiles
   winget validate --manifest $m
   winget install --manifest $m
   ```

   Comprobar que se instala sin preguntas, que la app abre y que
   `winget list "Pyro Studio"` la muestra con su versión.

3. Enviarlos con [wingetcreate](https://github.com/microsoft/winget-create), que
   crea el fork y el pull request en `microsoft/winget-pkgs` con la cuenta de GitHub
   de quien lo ejecuta:

   ```powershell
   winget install Microsoft.WingetCreate
   wingetcreate submit $m
   ```

   Un pull request por versión. Ahí corre la validación automática de Microsoft y
   después la revisión de un moderador.

## Decisiones

- **Identificador:** `cgarciagl.PyroStudio`. No conviene cambiarlo después del primer
  envío, porque winget lo trataría como otro programa.
- **Instalador:** el NSIS (`_x64-setup.exe`), que se instala por usuario y sin
  administrador. El MSI no se declara, para no mezclar dos formas de instalar.
- **`ProductCode: Pyro Studio`** es la clave de desinstalación que escribe el
  instalador de Tauri (el `productName`). Si cambia `productName` en
  `tauri.conf.json`, hay que cambiarlo también en el script.
- La app se sigue actualizando sola; winget lee la versión instalada del registro de
  Windows.

Referencia: [guía de manifiestos de winget-pkgs](https://github.com/microsoft/winget-pkgs/blob/master/doc/Authoring.md).
