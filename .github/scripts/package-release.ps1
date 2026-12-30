# Empaqueta Sillar para Releases: zip con sillar.exe, LICENSE, THIRD-PARTY-NOTICES.txt y un LEEME
# corto, y el instalador (el mismo programa con las licencias pegadas detras), cada uno con su SHA-256.
# Lo llama .github/workflows/release.yml y se puede ejecutar a mano sobre cualquier build release:
#   pwsh .github/scripts/package-release.ps1 -Exe <ruta\sillar.exe> -Tag v0.1.0 -OutDir <carpeta>
# No toca nada fuera de -OutDir (y de su carpeta temporal, que borra).
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Exe,
    [Parameter(Mandatory)][string]$Tag,
    [Parameter(Mandatory)][string]$OutDir
)
$ErrorActionPreference = 'Stop'

$repo = Resolve-Path (Join-Path $PSScriptRoot '..\..')
$license = Join-Path $repo 'LICENSE'
# Avisos que las licencias de los datos y bibliotecas de terceros exigen junto al binario.
$notices = Join-Path $repo 'THIRD-PARTY-NOTICES.txt'
if (-not (Test-Path -LiteralPath $Exe)) { throw "No existe el ejecutable: $Exe" }
if (-not (Test-Path -LiteralPath $license)) { throw "No existe LICENSE en $repo" }
if (-not (Test-Path -LiteralPath $notices -PathType Leaf)) { throw "No existe THIRD-PARTY-NOTICES.txt en $repo" }
if ($Tag -notmatch '^[A-Za-z0-9._-]+$') { throw "Etiqueta no valida para un nombre de archivo: $Tag" }

# Privacidad: el exe no debe llevar rutas de usuario de la maquina que compila (ni el usuario ni el
# directorio de trabajo). Rutas del tipo /rustc/<hash>/ de la biblioteca estandar no cuentan.
$bytes = [System.IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $Exe))
$ascii = [System.Text.Encoding]::GetEncoding(28591).GetString($bytes)

# Una compilacion de ensayo confia en claves de usar y tirar y no se publica nunca. Se mira el ejecutable, en
# ASCII y en UTF-16.
$marca = 'SILLAR-COMPILACION-DE-ENSAYO'
if ($ascii.Contains($marca) -or $ascii.Contains($marca.ToCharArray() -join "`0")) {
    throw "El ejecutable es una compilacion de ensayo ($marca): no se empaqueta."
}

$prohibidos = @($env:USERNAME, $env:USERPROFILE, $repo.Path) | Where-Object { $_ -and $_.Length -ge 4 }
$fallos = @()
foreach ($p in $prohibidos) {
    foreach ($forma in @($p, $p.Replace('\', '/'))) {
        if ($ascii.IndexOf($forma, [StringComparison]::OrdinalIgnoreCase) -ge 0) { $fallos += $forma }
    }
    $u16 = [System.Text.Encoding]::Unicode.GetString($bytes)
    if ($u16.IndexOf($p, [StringComparison]::OrdinalIgnoreCase) -ge 0) { $fallos += "$p (UTF-16)" }
}
if ($fallos.Count -gt 0) {
    throw "El ejecutable contiene rutas o nombres de la maquina de compilacion: $($fallos -join ', '). Compila con --remap-path-prefix."
}

# Cifrado: la variable que en las pruebas aparta el del sistema (funcion `pruebas`) no puede estar en lo que se publica.
if ($ascii.Contains('SILLAR_CRIPTO')) { throw "El ejecutable lleva ganchos de prueba: contiene SILLAR_CRIPTO." }

# Un Windows recien instalado no trae esta biblioteca de Visual C++: el programa no arrancaria.
if ($ascii.Contains('VCRUNTIME140')) { throw "El ejecutable necesita VCRUNTIME140.dll. Compila con -C target-feature=+crt-static." }

$name = "sillar-$Tag-windows-x64"
$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("sillar-pack-" + [guid]::NewGuid().ToString('N'))
$stage = Join-Path $tmp $name
New-Item -ItemType Directory -Force -Path $stage | Out-Null
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = (Resolve-Path -LiteralPath $OutDir).Path
try {
    Copy-Item -LiteralPath $Exe -Destination (Join-Path $stage 'sillar.exe')
    Copy-Item -LiteralPath $license -Destination (Join-Path $stage 'LICENSE')
    Copy-Item -LiteralPath $notices -Destination (Join-Path $stage 'THIRD-PARTY-NOTICES.txt')

    $readme = @"
Sillar $Tag (Windows x64)
=========================

Sillar is a web browser written from scratch in Rust, with no third-party crates.
Project: https://github.com/sillar-dev/Sillar

!! Early development software. Not ready for daily use, no security audit yet. !!
!! This executable is NOT digitally signed, so Windows SmartScreen will warn you  !!
!! ("Windows protected your PC"). Click "More info" and then "Run anyway" if you   !!
!! trust it. You can verify the download against the .sha256 file in the release.  !!

How to run
----------
1. Extract this zip anywhere (a normal user folder is fine; no installation needed).
2. Double-click sillar.exe.

Requirements: Windows 11, 64-bit. Nothing else to install: sillar.exe is self-contained
(it starts its own helper processes from the same file).

Your data
---------
Sillar has no telemetry. To try it without touching your normal profile, run from a terminal:

    sillar.exe --perfil=C:\path\to\a\temporary\folder

To remove Sillar, delete the extracted folder (and the profile folder, if you used one).

License: Mozilla Public License 2.0 (see LICENSE). No warranty.
Source code: https://github.com/sillar-dev/Sillar, at the tag of this version.
Third-party data and runtime libraries keep their own licenses (see THIRD-PARTY-NOTICES.txt).
"@
    # CRLF y sin BOM: se abre bien en el Bloc de notas.
    [System.IO.File]::WriteAllText((Join-Path $stage 'README.txt'), ($readme -replace "`r?`n", "`r`n"), (New-Object System.Text.UTF8Encoding($false)))

    $zip = Join-Path $OutDir "$name.zip"
    if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
    Compress-Archive -Path $stage -DestinationPath $zip -CompressionLevel Optimal

    $hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    # Formato de sha256sum: "<hash>  <archivo>".
    [System.IO.File]::WriteAllText("$zip.sha256", "$hash  $name.zip`n", (New-Object System.Text.UTF8Encoding($false)))
    Write-Host "OK: $zip"
    Write-Host "SHA-256: $hash"

    # El instalador: el programa se reconoce como tal por el nombre del archivo, y de la cola saca las
    # licencias que instala (el formato lo lee crates/setup).
    $setupName = "sillar-setup-$Tag-windows-x64.exe"
    $setup = Join-Path $OutDir $setupName
    $first = [System.IO.File]::ReadAllBytes($license)
    $second = [System.IO.File]::ReadAllBytes($notices)
    $out = [System.IO.File]::Create($setup)
    try {
        foreach ($part in @($bytes, $first, $second, [BitConverter]::GetBytes([uint32]$first.Length),
                [BitConverter]::GetBytes([uint32]$second.Length), [System.Text.Encoding]::ASCII.GetBytes('SILLARL1'))) {
            $out.Write($part, 0, $part.Length)
        }
    } finally { $out.Dispose() }
    $setupHash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
    [System.IO.File]::WriteAllText("$setup.sha256", "$setupHash  $setupName`n", (New-Object System.Text.UTF8Encoding($false)))
    Write-Host "OK: $setup"
    Write-Host "SHA-256: $setupHash"
} finally {
    Remove-Item -LiteralPath $tmp -Recurse -Force -ErrorAction SilentlyContinue
}
