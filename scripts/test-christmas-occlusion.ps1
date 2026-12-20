param([Parameter(Mandatory)][string]$Renderer)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Windows.Forms
$type=[Reflection.Assembly]::LoadFile((Resolve-Path -LiteralPath $Renderer).Path).GetType('DesktopWindows',$true)
# 只调用遮挡判定，不启动降雪、事件钩子或桌面枚举。
$tracker=[Runtime.Serialization.FormatterServices]::GetUninitializedObject($type)
$flags=[Reflection.BindingFlags]'Instance,NonPublic'
$type.GetField('className',$flags).SetValue($tracker,[Text.StringBuilder]::new(128))
$read=$type.GetMethod('ReadWindow',$flags)
$hostField=$type.GetField('islandProcess',$flags)
function Test-SnowWindow([int]$Style,[uint32]$HostId,[bool]$Expected) {
    $hostField.SetValue($tracker,$HostId)
    $window=New-Object System.Windows.Forms.NativeWindow
    $parameters=New-Object System.Windows.Forms.CreateParams
    $parameters.Style=-1879048192
    $parameters.ExStyle=$Style
    $parameters.X=-20000
    $parameters.Y=-20000
    $parameters.Width=560
    $parameters.Height=220
    try {
        $window.CreateHandle($parameters)
        $actual=$read.Invoke($tracker,@($window.Handle,$null))
        if ($actual -ne $Expected) {throw "style=$Style host=$HostId expected=$Expected actual=$actual"}
    } finally { $window.DestroyHandle() }
}
# 同进程的设置窗和其他应用的工具窗仍遮挡，岛体在输入和非输入态都保留透明区。
Test-SnowWindow 0 $PID $true
Test-SnowWindow 0x88 0 $true
Test-SnowWindow 0x08000088 $PID $false
Test-SnowWindow 0x88 $PID $false
