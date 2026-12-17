# Register the extracted copy for this user. Run again after moving it.
param([switch]$Remove)

$ErrorActionPreference = 'Stop'
$name = 'Cloak Dev T'
$binary = Join-Path $PSScriptRoot 'bin\cloak-desktop.exe'
$command = '"' + $binary + '" "%1"'
$scheme = 'Software\Classes\cloak-dev-t'
$classes = [Microsoft.Win32.Registry]::CurrentUser
$menu = [Environment]::GetFolderPath('Programs')
$shortcut = Join-Path $menu "$name.lnk"
$shell = New-Object -ComObject WScript.Shell

if ($Remove) {
    $startupFolder = [Environment]::GetFolderPath('Startup', 'DoNotVerify')
    $startup = Join-Path $startupFolder "$name.lnk"
    if (Test-Path -LiteralPath $startup -PathType Leaf) {
        $item = Get-Item -LiteralPath $startup
        $login = $shell.CreateShortcut($startup)
        if (-not ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -and
            $login.TargetPath -eq $binary -and $login.Arguments -eq '' -and
            $login.Description -eq 'Open Cloak Dev T when you sign in' -and $login.WindowStyle -eq 1) {
            Remove-Item -LiteralPath $startup
            Write-Output 'Removed this copy from Startup.'
        }
    }
    $open = $classes.OpenSubKey("$scheme\shell\open\command")
    if ($open) {
        $current = $open.GetValue('')
        $open.Dispose()
        if ($current -eq $command) {
            $classes.DeleteSubKeyTree($scheme)
            Write-Output 'Removed this copy as the cloak-dev-t link handler.'
        }
    }
    if ((Test-Path -LiteralPath $shortcut) -and ($shell.CreateShortcut($shortcut).TargetPath -eq $binary)) {
        Remove-Item -LiteralPath $shortcut
        Write-Output 'Removed this copy from Start.'
    }
    return
}

$link = $shell.CreateShortcut($shortcut)
$link.TargetPath = $binary
$link.Arguments = ''
$link.WorkingDirectory = Split-Path -Parent $binary
$link.Description = 'Chat, work with files and manage local models'
$link.Save()

$key = $classes.CreateSubKey($scheme)
$key.SetValue('', "URL:$name")
$key.SetValue('URL Protocol', '')
$key.Dispose()

$icon = $classes.CreateSubKey("$scheme\DefaultIcon")
$icon.SetValue('', '"' + $binary + '",0')
$icon.Dispose()

$open = $classes.CreateSubKey("$scheme\shell\open\command")
$open.SetValue('', $command)
$open.Dispose()
Write-Output 'Added Cloak Dev T to Start and registered cloak-dev-t links.'
