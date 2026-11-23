#Requires -RunAsAdministrator
# Installe rust-mesh comme service Windows.
# Prérequis : mesh.exe et wintun.dll dans le même dossier (wintun.dll
# doit se trouver À CÔTÉ de mesh.exe).
param(
    [string]$InstallDir = "$env:ProgramFiles\rust-mesh",
    [string]$Source = "."
)
$ErrorActionPreference = "Stop"

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
Copy-Item "$Source\mesh.exe" $InstallDir -Force
if (Test-Path "$Source\wintun.dll") {
    Copy-Item "$Source\wintun.dll" $InstallDir -Force
} else {
    Write-Warning "wintun.dll introuvable dans $Source : copiez-le a cote de mesh.exe."
}

$bin = "`"$InstallDir\mesh.exe`" up"
if (Get-Service -Name "rust-mesh" -ErrorAction SilentlyContinue) {
    Stop-Service rust-mesh -ErrorAction SilentlyContinue
    sc.exe delete rust-mesh | Out-Null
    Start-Sleep -Seconds 1
}
New-Service -Name "rust-mesh" -DisplayName "rust-mesh VPN" `
    -Description "VPN mesh WireGuard en espace utilisateur" `
    -BinaryPathName $bin -StartupType Automatic | Out-Null
sc.exe failure rust-mesh reset= 86400 actions= restart/5000 | Out-Null

# TODO : un vrai service Windows doit enregistrer un gestionnaire de controle
# (service control handler, ex. crate `windows-service`). Tant que mesh.exe ne
# l'implemente pas, le SCM peut signaler un echec de demarrage (erreur 1053)
# alors que le processus tourne. En attendant, lancer `mesh.exe up` depuis une
# console administrateur ou via une tache planifiee "au demarrage" (SYSTEM).
Write-Host "Service rust-mesh installe. Demarrer : Start-Service rust-mesh"
