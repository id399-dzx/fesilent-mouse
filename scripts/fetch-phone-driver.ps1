# 取手机屏用的虚拟显示驱动（F-1124），只在 CI 里用。校验和对不上就停，不会编进来路不明的文件。
# 换版本：改下面三个值，并核对 crates/platform-windows/src/phone_display 里写的几个事实还成立。
[CmdletBinding()]
param([Parameter(Mandatory)][string]$OutputDirectory)

$ErrorActionPreference = 'Stop'
$version = '26.12.3'
$name = 'VirtualDisplayDriver-x64.Driver.Only.zip'
$sha256 = '9238068c6288e05445381e7bfb111d71e1a554d44f5f9293d5156d181c83c066'
$url = "https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/download/$version/$name"

New-Item -ItemType Directory -Path $OutputDirectory -Force | Out-Null
$zip = Join-Path $OutputDirectory $name
for ($try = 1; ; $try++) {
    try { Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing; break }
    catch { if ($try -ge 4) { throw }; Start-Sleep -Seconds (5 * $try) }
}
$actual = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actual -ne $sha256) { throw "$name 的校验和不对：$actual" }
Expand-Archive -LiteralPath $zip -DestinationPath $OutputDirectory -Force
$inf = Get-ChildItem $OutputDirectory -Recurse -Filter 'MttVDD.inf' | Select-Object -First 1
if (-not $inf) { throw "$name 里没有 MttVDD.inf" }
foreach ($file in 'MttVDD.inf', 'mttvdd.cat', 'MttVDD.dll') {
    if (-not (Test-Path (Join-Path $inf.DirectoryName $file))) { throw "$name 里没有 $file" }
}
$signature = Get-AuthenticodeSignature (Join-Path $inf.DirectoryName 'mttvdd.cat')
if ($signature.Status -ne 'Valid') { throw "驱动的签名无效：$($signature.StatusMessage)" }
Write-Host "驱动 $version，签名：$($signature.SignerCertificate.Subject)"
Write-Output $inf.DirectoryName
