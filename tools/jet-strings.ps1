# Inserts the strings of a JSON array file into a Jet 4 database with a text
# index (row id = position in the array), to compare Jet's index keys with
# MoneyRebuilt's encoder. 32-bit PowerShell only (Jet 4.0 is 32-bit):
#   C:\Windows\SysWOW64\WindowsPowerShell\v1.0\powershell.exe -File tools\jet-strings.ps1 -Json s.json -Out s.mdb
param([Parameter(Mandatory)] [string]$Json, [Parameter(Mandatory)] [string]$Out)
$ErrorActionPreference = 'Stop'
$strings = [System.IO.File]::ReadAllText($Json, [System.Text.Encoding]::UTF8) | ConvertFrom-Json
if (Test-Path $Out) { Remove-Item $Out }
$cs = "Provider=Microsoft.Jet.OLEDB.4.0;Jet OLEDB:Engine Type=5;Data Source=$Out"
$cat = New-Object -ComObject ADOX.Catalog
$cat.Create($cs) | Out-Null
$c = New-Object -ComObject ADODB.Connection
$c.Open($cs)
$c.Execute("CREATE TABLE T (id LONG, s TEXT(255))") | Out-Null
$c.Execute("CREATE INDEX ix_s ON T (s)") | Out-Null
$rs = New-Object -ComObject ADODB.Recordset
$rs.Open("T", $c, 1, 3, 2)
$c.BeginTrans() | Out-Null
$i = 0
foreach ($s in $strings) {
    $rs.AddNew()
    $rs.Fields.Item('id').Value = $i
    $rs.Fields.Item('s').Value = [string]$s
    $rs.Update()
    $i++
}
$c.CommitTrans() | Out-Null
$rs.Close()
$c.Close()
"$i rows"
