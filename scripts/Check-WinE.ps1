param([switch]$SelfTest)
$ErrorActionPreference = 'Stop'
$verbs = @(
    'Software\Classes\Folder\shell\open\command'
    'Software\Classes\Folder\shell\explore\command'
    'Software\Classes\CLSID\{52205fd8-5dfb-447d-801a-d0b52f2e83e1}\shell\opennewwindow\command'
)
$embedded = Join-Path $PSScriptRoot 'Luce Core\Modules\Luce Explorer\Luce Explorer.exe'
$standalone = Join-Path $PSScriptRoot 'Luce Explorer\Luce Explorer.exe'

function Get-LuceHandler([string]$Verb) {
    $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($Verb, $false)
    if (!$key) { return '' }
    try {
        if ($key.ValueCount -ne 2 -or $key.SubKeyCount -ne 0 -or
            $key.GetValue('DelegateExecute', $null) -cne '' -or
            $key.GetValueKind('') -ne 'String' -or $key.GetValueKind('DelegateExecute') -ne 'String') {
            return 'conflict'
        }
        $cmd = $key.GetValue('')
        if (!$cmd) { return 'conflict' }
        return $cmd
    } finally { $key.Dispose() }
}

function Test-LuceHandlers([string[]]$Actual, [string]$Exe) {
    if ($Actual.Count -ne 3) { return $false }
    if (!$Exe) { return ($Actual -join '') -ceq '' }
    $folder = '"{0}" "%1"' -f $Exe
    return ($Actual[0] -ceq $folder -and $Actual[1] -ceq $folder -and $Actual[2] -ceq ('"{0}"' -f $Exe))
}

if ($SelfTest) {
    $off = @('', '', '')
    if (!(Test-LuceHandlers $off '') -or (Test-LuceHandlers $off $embedded)) { throw 'off' }
    foreach ($file in $embedded, $standalone) {
        $sample = @('"' + $file + '" "%1"')
        $values = @($sample[0], $sample[0], ('"' + $file + '"'))
        if (!(Test-LuceHandlers $values $file) -or (Test-LuceHandlers $values '')) { throw 'on' }
        for ($i = 0; $i -lt 3; $i++) {
            $bad = $values.Clone()
            $bad[$i] = 'conflict'
            if (Test-LuceHandlers $bad $file) { throw 'conflict' }
            $bad[$i] = ''
            if (Test-LuceHandlers $bad $file) { throw 'partial' }
        }
    }
    Write-Output 'OK'
    return
}

if ($PSScriptRoot -ne [Environment]::GetFolderPath('DesktopDirectory')) {
    throw 'Распакуйте комплект прямо на рабочий стол отдельной тестовой учётной записи.'
}
foreach ($file in $standalone, (Join-Path $PSScriptRoot 'Luce Core\Luce Core.exe')) {
    if (!(Test-Path -LiteralPath $file -PathType Leaf)) { throw "Файл отсутствует — $file" }
}
if ((Read-Host "Текущий пользователь — $env:USERNAME. Только в отдельном тестовом профиле введите TEST") -cne 'TEST') { return }
$report = Join-Path $PSScriptRoot ('Win-E-{0}.txt' -f (Get-Date -Format 'yyyyMMdd-HHmmss-fff'))
$steps = @(
    @{ action='Создайте на рабочем столе пустую папку «Проверка папки».'; exe='' }
    @{ action='В Core → Luce Explorer нажмите переключатель замены и отмените подтверждение.'; exe='' }
    @{ action='Включите замену в Core и подтвердите.'; exe=$embedded }
    @{ action='Выключите замену во встроенном Explorer. Проверьте, что Core показывает выключенный переключатель.'; exe='' }
    @{ action='Включите замену во встроенном Explorer. Проверьте переключатель в Core.'; exe=$embedded }
    @{ action='Выключите замену через Core. Выйдите из встроенного Explorer через трей.'; exe='' }
    @{ action='Запустите отдельный Explorer с рабочего стола и включите в нём замену.'; exe=$standalone }
    @{ action='Выйдите из Explorer через трей. В Core выберите перенос и отмените подтверждение.'; exe=$standalone }
    @{ action='Выйдите из Explorer через трей. Подтвердите перенос в Core.'; exe=$embedded }
    @{ action='Выйдите из Explorer через трей. В Core подтвердите возврат отдельной копии.'; exe=$standalone }
    @{ action='Отключите замену в отдельном Explorer.'; exe='' }
)
Write-Host "Отчёт — $report"
Write-Host 'При остановке отключите замену в активной копии. Сохраните обе папки до возврата Проводника Windows.'
function Confirm-LuceStep($step) {
    $expected = if ($step.exe) { $step.exe } else { 'Проводник Windows' }
    $actual = @(foreach ($verb in $verbs) { Get-LuceHandler $verb })
    if (!(Test-LuceHandlers $actual $step.exe)) { throw 'Привязки отличаются от ожидаемых. Не продолжайте перенос.' }
    Write-Host "Ожидается — $expected"
    foreach ($operation in 'Откройте созданную папку двойным щелчком', 'Нажмите Win+E') {
        if ((Read-Host "$operation. Открылось ожидаемое окно? Введите 1 для подтверждения") -ne '1') {
            throw "Нет подтверждения. $operation"
        }
        if ($step.exe) {
            $running = @(Get-Process -Name 'Luce Explorer' -ErrorAction SilentlyContinue |
                Where-Object { $_.SessionId -eq [Diagnostics.Process]::GetCurrentProcess().SessionId })
            if ($running.Path -notcontains $step.exe -or @($running | Where-Object { $_.Path -ne $step.exe }).Count) {
                throw 'Запущена другая копия Explorer или ожидаемый процесс не найден.'
            }
        }
    }
}
for ($i = 0; $i -lt $steps.Count; $i++) {
    $step = $steps[$i]
    $label = '{0}/{1} — {2}' -f ($i + 1), $steps.Count, $step.action
    Write-Host $label
    if ((Read-Host 'Enter — проверить. 0 — остановить') -ne '') { return }
    try {
        Confirm-LuceStep $step
        Add-Content -LiteralPath $report -Encoding UTF8 -Value "OK — $label"
    } catch {
        Add-Content -LiteralPath $report -Encoding UTF8 -Value "СТОП — $label — $_"
        throw
    }
}
Write-Host 'Проверка завершена. Возврат к Проводнику Windows подтверждён.'
