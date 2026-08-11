$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms

$repositoryRoot = Split-Path -Parent $PSScriptRoot
$executable = Join-Path $repositoryRoot 'target\release\privacyguard.exe'
$agentExecutable = Join-Path $repositoryRoot 'target\release\privacyguard-agent.exe'
$configuration = Join-Path $repositoryRoot 'tests\fixtures\runtime-remove.yaml'
$originalClipboard = [System.Windows.Forms.Clipboard]::GetDataObject()
$privacyGuardProcess = $null

function Set-TestClipboardValue {
    param([Parameter(Mandatory = $true)][string]$Value)

    for ($attempt = 0; $attempt -lt 10; $attempt++) {
        try {
            Set-Clipboard -Value $Value
            return
        }
        catch [System.Runtime.InteropServices.ExternalException] {
            Start-Sleep -Milliseconds 100
        }
    }
    throw 'could not acquire the clipboard for the smoke test'
}

try {
    $privacyGuardProcess = Start-Process `
        -FilePath $agentExecutable `
        -ArgumentList @('--config', $configuration) `
        -WindowStyle Hidden `
        -PassThru

    $ready = $false
    for ($attempt = 0; $attempt -lt 20; $attempt++) {
        Start-Sleep -Milliseconds 250
        & $executable status *> $null
        if ($LASTEXITCODE -eq 0) {
            $ready = $true
            break
        }
    }
    if (-not $ready) {
        throw 'status did not become running'
    }

    $zeroWidthSpace = [char]0x200B
    Set-TestClipboardValue ('A' + $zeroWidthSpace + 'B https://example.test/?utm_source=x&q=1')
    $expected = 'AB https://example.test/?q=1'
    $actual = ''
    for ($attempt = 0; $attempt -lt 20; $attempt++) {
        Start-Sleep -Milliseconds 200
        $actual = Get-Clipboard -Raw
        if ($actual -eq $expected) {
            break
        }
    }
    if ($actual -ne $expected) {
        throw "sanitize mismatch: $actual"
    }

    & $executable pause *> $null
    Start-Sleep -Milliseconds 700
    $pausedValue = 'P https://example.test/?utm_source=x'
    Set-TestClipboardValue $pausedValue
    Start-Sleep -Milliseconds 800
    if ((Get-Clipboard -Raw) -ne $pausedValue) {
        throw 'pause did not preserve input'
    }

    & $executable resume *> $null
    Start-Sleep -Milliseconds 700
    Set-TestClipboardValue 'R https://example.test/?gclid=x'
    $expectedAfterResume = 'R https://example.test/'
    for ($attempt = 0; $attempt -lt 20; $attempt++) {
        Start-Sleep -Milliseconds 200
        $actual = Get-Clipboard -Raw
        if ($actual -eq $expectedAfterResume) {
            break
        }
    }
    if ($actual -ne $expectedAfterResume) {
        throw "resume mismatch: $actual"
    }

    & $executable stop *> $null
    if (-not $privacyGuardProcess.WaitForExit(5000)) {
        throw 'graceful stop timed out'
    }
    Write-Output 'RUNTIME_OK sanitize pause resume stop'
}
finally {
    if ($null -ne $privacyGuardProcess -and -not $privacyGuardProcess.HasExited) {
        Stop-Process -Id $privacyGuardProcess.Id -Force
    }
    if ($null -ne $originalClipboard) {
        [System.Windows.Forms.Clipboard]::SetDataObject($originalClipboard, $true)
    }
}
