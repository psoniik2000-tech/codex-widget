use anyhow::{ensure, Result};
use std::{os::windows::process::CommandExt, process::Command};
const PACKAGE: &str = r#"
$ErrorActionPreference='Stop'
$pkg=Get-AppxPackage -Name OpenAI.Codex | Select-Object -First 1
if(!$pkg){exit 2}
$app=($pkg | Get-AppxPackageManifest).Package.Applications.Application | Where-Object Id -eq 'App' | Select-Object -First 1
$exe=Join-Path $pkg.InstallLocation ($app.Executable.Replace('/','\'))
if(!(Test-Path -LiteralPath $exe)){exit 3}
function Get-DesktopProcess { Get-Process -Name ([IO.Path]::GetFileNameWithoutExtension($exe)) -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq $exe -and $_.SessionId -eq (Get-Process -Id $PID).SessionId} }
"#;
fn run(code: &str) -> Result<()> {
    let output = Command::new(
        std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32/WindowsPowerShell/v1.0/powershell.exe"),
    )
    .creation_flags(0x08000000)
    .args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        &format!("{PACKAGE}\n{code}"),
    ])
    .output()?;
    ensure!(
        output.status.success(),
        "Codex Desktop, код {}",
        output.status.code().unwrap_or(-1)
    );
    Ok(())
}
pub fn stop() -> Result<()> {
    run(r#"
$old=@(Get-DesktopProcess)
foreach($p in $old){if($p.MainWindowHandle -ne 0){[void]$p.CloseMainWindow()}}
for($i=0;$i -lt 25 -and (Get-DesktopProcess);$i++){Start-Sleep -Milliseconds 200}
if(Get-DesktopProcess | Where-Object MainWindowHandle -ne 0){exit 4}
foreach($p in $old){if(!$p.HasExited -and $p.Path -eq $exe){$p.Kill()}}
for($i=0;$i -lt 20 -and (Get-DesktopProcess);$i++){Start-Sleep -Milliseconds 150}
if(Get-DesktopProcess){exit 5}
exit 0
"#)
}
pub fn start() -> Result<()> {
    run(r#"
Start-Process -FilePath "$env:SystemRoot\explorer.exe" -ArgumentList ("shell:AppsFolder\"+$pkg.PackageFamilyName+"!App") -WindowStyle Hidden
for($i=0;$i -lt 75;$i++){Start-Sleep -Milliseconds 200;if(Get-DesktopProcess | Where-Object MainWindowHandle -ne 0){exit 0}}
exit 6
"#)
}
#[test]
#[ignore = "Requires installed and running Codex Desktop"]
fn detect_installed() {
    run("if(!(Get-DesktopProcess)){exit 7};exit 0").unwrap()
}
