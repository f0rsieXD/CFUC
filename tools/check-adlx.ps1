# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 f0rsieXD

<#
.SYNOPSIS
  Checks the ADLX interface declarations in src/hw/amdgpu.rs against AMD's headers.

.DESCRIPTION
  CFUC calls AMD's driver through hand-written vtable structs. A slot in the
  wrong place, or the wrong argument type, would call the wrong driver function.
  There is no Radeon card (and no C compiler) in the build environment, so this
  script compares every vtable struct in amdgpu.rs with the C vtable of the same
  interface in AMD's ADLX SDK: slot order, argument count and argument types.

  The SDK is not part of this repository. Get it from
  https://github.com/GPUOpen-LibrariesAndSDKs/ADLX (folder SDK/Include) and pass
  that folder as -Headers.

.EXAMPLE
  .\tools\check-adlx.ps1 -Headers C:\src\ADLX\SDK\Include
#>
param(
    [Parameter(Mandatory)][string]$Headers,
    [string]$Source = ''
)

$ErrorActionPreference = 'Stop'
if (-not $Source) { $Source = Join-Path (Split-Path -Parent $MyInvocation.MyCommand.Path) '..\src\hw\amdgpu.rs' }

# Rust struct -> the C vtable(s) it must match. "Exact" structs must list every slot
# of the C vtable; the others only need to agree up to the last slot they declare.
$map = [ordered]@{
    BaseVtbl            = @{ C = @('IADLXInterfaceVtbl'); Exact = $false }
    SystemVtbl          = @{ C = @('IADLXSystemVtbl'); Exact = $false }
    ListVtbl            = @{ C = @('IADLXGPUListVtbl', 'IADLXManualFanTuningStateListVtbl'); Exact = $false }
    GpuVtbl             = @{ C = @('IADLXGPUVtbl'); Exact = $true }
    TuningServicesVtbl  = @{ C = @('IADLXGPUTuningServicesVtbl'); Exact = $true }
    FanTuningVtbl       = @{ C = @('IADLXManualFanTuning1Vtbl'); Exact = $true }
    FanStateVtbl        = @{ C = @('IADLXManualFanTuningStateVtbl'); Exact = $true }
    PerfVtbl            = @{ C = @('IADLXPerformanceMonitoringServicesVtbl'); Exact = $false }
    MetricsVtbl         = @{ C = @('IADLXGPUMetricsVtbl'); Exact = $false }
    MetricsSupportVtbl  = @{ C = @('IADLXGPUMetricsSupportVtbl'); Exact = $false }
}
# FanTuningVtbl without the "1" methods must also be a prefix of the plain interface.
$alsoPrefix = @{ FanTuningVtbl = 'IADLXManualFanTuningVtbl' }

function Norm([string]$s) { ($s -replace '_', '').ToLowerInvariant() }

function Convert-CType([string]$t) {
    $t = ($t -replace '\bconst\b', '' -replace '\s+', ' ').Trim() -replace '\s*\*', '*'
    $exact = @{
        'adlx_bool*' = '*mut u8'; 'adlx_int*' = '*mut i32'; 'adlx_uint*' = '*mut u32'
        'adlx_double*' = '*mut f64'; 'adlx_int64*' = '*mut i64'
        'adlx_int' = 'i32'; 'adlx_uint' = 'u32'; 'adlx_bool' = 'u8'
        'ADLX_IntRange*' = '*mut IntRange'; 'ADLX_GPU_TYPE*' = '*mut i32'; 'ADLX_ASIC_FAMILY_TYPE*' = '*mut i32'
        'char**' = '*mut *const c_char'; 'wchar_t*' = '*const u16'; 'void**' = '*mut P'
    }
    if ($exact.ContainsKey($t)) { return $exact[$t] }
    if ($t -match '^IADLX\w+\*\*$') { return '*mut P' }
    if ($t -match '^IADLX\w+\*$') { return 'P' }
    return "?$t"
}

function Convert-CReturn([string]$t) {
    switch ($t.Trim()) {
        'ADLX_RESULT' { 'R' }
        'adlx_long' { 'i32' }
        'adlx_uint' { 'u32' }
        { $_ -in 'adlx_uint8', 'adlx_bool' } { 'u8' }
        default { "?$t" }
    }
}

# ---- C side ----------------------------------------------------------------------------------
$text = (Get-ChildItem -Path $Headers -Recurse -Filter *.h | ForEach-Object { Get-Content -Raw $_.FullName }) -join "`n"
$c = @{}
foreach ($m in [regex]::Matches($text, '(?s)typedef\s+struct\s+(\w+Vtbl)\s*\{(.*?)\}\s*\w*Vtbl\s*;')) {
    $name = $m.Groups[1].Value
    if ($c.ContainsKey($name)) { continue }
    $slots = @()
    foreach ($s in [regex]::Matches($m.Groups[2].Value, '(?m)^\s*(?<ret>[\w ]+?)\s*\(\s*ADLX_STD_CALL\s*\*\s*(?<name>\w+)\s*\)\s*\((?<args>[^)]*)\)\s*;')) {
        $args = @($s.Groups['args'].Value -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
        # The first argument is always the object itself.
        $types = @($args | Select-Object -Skip 1 | ForEach-Object {
                $p = $_ -replace '\s*\b\w+$', ''   # drop the parameter name
                Convert-CType $p
            })
        $slots += [pscustomobject]@{ Name = $s.Groups['name'].Value; Ret = (Convert-CReturn $s.Groups['ret'].Value); Args = $types }
    }
    $c[$name] = $slots
}
if ($c.Count -eq 0) { throw "No ADLX vtables found under $Headers. Is this the SDK/Include folder?" }

# ---- Rust side -------------------------------------------------------------------------------
$rust = Get-Content -Raw $Source
$rs = @{}
foreach ($m in [regex]::Matches($rust, '(?ms)^struct\s+(\w+Vtbl)\s*\{\r?\n(.*?)^\}')) {
    $slots = @()
    foreach ($line in ($m.Groups[2].Value -split "`n")) {
        if ($line -notmatch '^\s+(?<n>\w+):\s*(?<t>.+?),\s*$') { continue }
        $t = $Matches['t'].Trim()
        $slot = [pscustomobject]@{ Name = $Matches['n']; Pad = $false; Ret = ''; Args = @() }
        if ($t -eq 'Pad') { $slot.Pad = $true }
        elseif ($t -match '^Sys<(?<a>.+)>$') { $slot.Ret = 'R'; $slot.Args = @($Matches['a'].Trim()) }
        elseif ($t -match '^unsafe extern "system" fn\((?<a>[^)]*)\)(?:\s*->\s*(?<r>\w+))?$') {
            $all = @($Matches['a'] -split ',' | ForEach-Object { $_.Trim() } | Where-Object { $_ })
            $slot.Ret = $Matches['r']
            $slot.Args = @($all | Select-Object -Skip 1)
        }
        else { $slot.Pad = $true; $slot.Name = "$($slot.Name) (unrecognised type: $t)" }
        $slots += $slot
    }
    $rs[$m.Groups[1].Value] = $slots
}

# ---- compare ---------------------------------------------------------------------------------
$problems = 0
$checked = 0
function Compare-Vtbl($rustName, $cName, [bool]$exact, [bool]$truncate = $false) {
    $r = $rs[$rustName]
    $cs = $c[$cName]
    if (-not $r) { Write-Host "MISSING  Rust struct $rustName"; $script:problems++; return }
    if (-not $cs) { Write-Host "MISSING  C vtable $cName in the headers"; $script:problems++; return }
    # A struct that serves two versions of an interface only has to match the older one up to its length.
    if ($truncate -and $r.Count -gt $cs.Count) { $r = @($r | Select-Object -First $cs.Count) }
    if ($r.Count -gt $cs.Count -or ($exact -and $r.Count -ne $cs.Count)) {
        Write-Host "COUNT    $rustName has $($r.Count) slots, $cName has $($cs.Count)"
        $script:problems++
    }
    for ($i = 0; $i -lt [Math]::Min($r.Count, $cs.Count); $i++) {
        $rr = $r[$i]; $cc = $cs[$i]
        $where = "$rustName[$i] vs $cName.$($cc.Name)"
        # Rust cannot name a field `type`, and one slot stands for At_GPUList / At_ManualFanTuningStateList.
        $fieldName = switch ($rr.Name) { 'gpu_type' { 'type' } default { $rr.Name } }
        $nameOk = if ($rr.Name -eq 'at_typed') { $cc.Name -like 'At_*' } else { (Norm $fieldName) -eq (Norm $cc.Name) }
        if (-not $nameOk) { Write-Host "ORDER    $where (Rust calls it $($rr.Name))"; $script:problems++; continue }
        $script:checked++
        if ($rr.Pad) { continue }
        if ($rr.Ret -ne $cc.Ret) { Write-Host "RETURN   $where : Rust $($rr.Ret), C $($cc.Ret)"; $script:problems++ }
        if ($rr.Args.Count -ne $cc.Args.Count) {
            Write-Host "ARGCOUNT $where : Rust $($rr.Args.Count), C $($cc.Args.Count)"; $script:problems++
            continue
        }
        for ($a = 0; $a -lt $cc.Args.Count; $a++) {
            if (($rr.Args[$a] -replace '\s', '') -ne ($cc.Args[$a] -replace '\s', '')) {
                Write-Host "ARGTYPE  $where arg $($a + 1): Rust '$($rr.Args[$a])', C '$($cc.Args[$a])'"
                $script:problems++
            }
        }
    }
}

foreach ($k in $map.Keys) {
    foreach ($cn in $map[$k].C) { Compare-Vtbl $k $cn $map[$k].Exact }
    if ($alsoPrefix.ContainsKey($k)) { Compare-Vtbl $k $alsoPrefix[$k] $false $true }
}

if ($problems -eq 0) {
    Write-Host "OK: $checked slots in $($map.Count) vtable structs agree with the ADLX headers."
    exit 0
}
Write-Host "$problems problem(s) found."
exit 1
