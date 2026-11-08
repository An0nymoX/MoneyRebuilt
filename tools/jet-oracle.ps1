# Cross-checks files written by mny-jet with the Jet 4.0 engine.
# 32-bit PowerShell only (Jet 4.0 is 32-bit):
#   ...\SysWOW64\WindowsPowerShell\v1.0\powershell.exe -File tools\jet-oracle.ps1 -Mode prepare -Path base.mdb
#   (rewrite base.mdb into ours.mdb with the jet_rewrite example)
#   ...\SysWOW64\WindowsPowerShell\v1.0\powershell.exe -File tools\jet-oracle.ps1 -Mode check -Path ours.mdb -Expect expect.json
param(
    [Parameter(Mandatory)] [ValidateSet('prepare', 'check')] [string]$Mode,
    [Parameter(Mandatory)] [string]$Path,
    [string]$Expect = ''
)
$ErrorActionPreference = 'Stop'
$cs = "Provider=Microsoft.Jet.OLEDB.4.0;Jet OLEDB:Engine Type=5;Data Source=$Path"

function Q($c, $sql) {
    $rs = $c.Execute($sql)
    $out = @()
    while (-not $rs.EOF) {
        $row = @()
        for ($i = 0; $i -lt $rs.Fields.Count; $i++) { $row += [string]$rs.Fields.Item($i).Value }
        $out += , ($row -join '|')
        $rs.MoveNext()
    }
    $rs.Close()
    return , $out
}

if ($Mode -eq 'prepare') {
    if (Test-Path $Path) { Remove-Item $Path }
    $cat = New-Object -ComObject ADOX.Catalog
    $cat.Create($cs) | Out-Null
    $c = New-Object -ComObject ADODB.Connection
    $c.Open($cs)
    $c.Execute("CREATE TABLE M (id LONG CONSTRAINT pk PRIMARY KEY, d DATETIME, t TEXT(50), g GUID, b BIT, x DOUBLE, m CURRENCY)") | Out-Null
    $c.Execute("CREATE INDEX i_td ON M (t, d)") | Out-Null
    $c.Execute("CREATE UNIQUE INDEX i_g ON M (g)") | Out-Null
    $c.Execute("CREATE INDEX i_bx ON M (b, x DESC)") | Out-Null
    $c.Execute("CREATE INDEX i_m ON M (m)") | Out-Null
    $words = @('Épargne', 'loyer', 'Crédit Auto', 'Prêt Jean-Louis', 'salaire', 'œuvre', 'Zèbre', 'abc', 'ABC', 'café')
    for ($i = 1; $i -le 400; $i++) {
        $t = $words[$i % $words.Count] + " $($i % 37)"
        $d = (Get-Date '2020-01-01').AddDays($i * 3).ToString('MM\/dd\/yyyy')
        $g = [guid]::NewGuid().ToString('B')
        $b = if ($i % 3 -eq 0) { 'True' } else { 'False' }
        $x = ($i - 200) * 1.25
        $m = ($i * 7 - 1000) / 4
        $c.Execute("INSERT INTO M (id, d, t, g, b, x, m) VALUES ($i, #$d#, '$t', '$g', $b, $x, $m)") | Out-Null
    }
    $c.Close()
    "prepared"
    exit 0
}

# check
$exp = [System.IO.File]::ReadAllText($Expect, [System.Text.Encoding]::UTF8) | ConvertFrom-Json
$c = New-Object -ComObject ADODB.Connection
$c.Open($cs)
$fail = 0
function Check($what, $got, $want) {
    if ("$got" -ne "$want") { "FAIL $what : got '$got' want '$want'"; $script:fail++ } else { "ok   $what" }
}
Check 'row count' (Q $c 'SELECT COUNT(*) FROM M')[0] $exp.count
# Seeks through each index.
foreach ($probe in $exp.probes) {
    $got = (Q $c "SELECT id FROM M WHERE $($probe.where) ORDER BY id") -join ','
    Check $probe.where $got $probe.ids
}
# Ordered scans (Jet walks the index for ORDER BY on an indexed column).
Check 'min id' (Q $c 'SELECT MIN(id) FROM M')[0] $exp.min
Check 'max id' (Q $c 'SELECT MAX(id) FROM M')[0] $exp.max
# Jet writes into our structures: inserts, updates, deletes.
for ($i = 0; $i -lt 150; $i++) {
    $id = 900000 + $i
    $g = [guid]::NewGuid().ToString('B')
    $c.Execute("INSERT INTO M (id, d, t, g, b, x, m) VALUES ($id, #01/02/2030#, 'jet ajout $i', '$g', True, $i, $i)") | Out-Null
}
$c.Execute("UPDATE M SET t = 'modifié par Jet' WHERE id = $($exp.update_id)") | Out-Null
$c.Execute("DELETE FROM M WHERE id = $($exp.delete_id)") | Out-Null
Check 'after Jet writes' (Q $c 'SELECT COUNT(*) FROM M')[0] ([int]$exp.count + 150 - 1)
Check 'Jet row found by text index' ((Q $c "SELECT id FROM M WHERE t = 'jet ajout 77'") -join ',') '900077'
Check 'Jet update found by text index' ((Q $c "SELECT id FROM M WHERE t = 'modifié par Jet'") -join ',') $exp.update_id
# Duplicate in the unique index must be refused.
$dupRefused = $false
try { $c.Execute("INSERT INTO M (id, g) VALUES (999999, '$($exp.existing_guid)')") | Out-Null } catch { $dupRefused = $true }
Check 'unique index enforced' $dupRefused 'True'
$c.Close()
# Compaction reads everything back through the engine.
$out = [System.IO.Path]::ChangeExtension($Path, '.compacted.mdb')
if (Test-Path $out) { Remove-Item $out }
$jro = New-Object -ComObject JRO.JetEngine
try {
    $jro.CompactDatabase("Provider=Microsoft.Jet.OLEDB.4.0;Data Source=$Path", "Provider=Microsoft.Jet.OLEDB.4.0;Jet OLEDB:Engine Type=5;Data Source=$out")
    "ok   compact"
} catch { "FAIL compact: $($_.Exception.Message)"; $fail++ }
"$fail failures"
