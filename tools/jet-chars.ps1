# Builds a Jet 4 database whose text index contains every BMP character
# (one row each, optionally followed by -Suffix), so the "General" collation
# codes can be read back from the index pages. Must run in 32-bit PowerShell (Jet 4.0 is 32-bit only):
#   C:\Windows\SysWOW64\WindowsPowerShell\v1.0\powershell.exe -File tools\jet-chars.ps1 -Out chars.mdb
param([Parameter(Mandatory)] [string]$Out, [string]$Suffix = "")
$ErrorActionPreference = 'Stop'
if (Test-Path $Out) { Remove-Item $Out }
$cs = "Provider=Microsoft.Jet.OLEDB.4.0;Jet OLEDB:Engine Type=5;Data Source=$Out"
$cat = New-Object -ComObject ADOX.Catalog
$cat.Create($cs) | Out-Null
$c = New-Object -ComObject ADODB.Connection
$c.Open($cs)
$c.Execute("CREATE TABLE T (id LONG, s TEXT(255))") | Out-Null
$c.Execute("CREATE INDEX ix_s ON T (s)") | Out-Null
$rs = New-Object -ComObject ADODB.Recordset
$rs.Open("T", $c, 1, 3, 2)   # keyset, optimistic, table
$c.BeginTrans() | Out-Null
$n = 0
$skipped = @()
for ($i = 1; $i -le 0xFFFF; $i++) {
    if ($i -ge 0xD800 -and $i -le 0xDFFF) { continue }
    try {
        $rs.AddNew()
        $rs.Fields.Item('id').Value = $i
        $v = ([string][char]$i) + $Suffix
        # A concatenated string must be unwrapped for the COM binder.
        $rs.Fields.Item('s').Value = [string]($v.ToString())
        $rs.Update()
        $n++
    } catch {
        try { $rs.CancelUpdate() } catch {}
        $skipped += $i
    }
    if ($n % 5000 -eq 0) { $c.CommitTrans() | Out-Null; $c.BeginTrans() | Out-Null }
}
$c.CommitTrans() | Out-Null
$rs.Close()
$c.Close()
"$n rows; skipped: " + (($skipped | ForEach-Object { 'U+{0:X4}' -f $_ }) -join ' ')
