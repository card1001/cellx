# Run from Windows with Microsoft Excel installed. No existing workbook is opened.
param(
    [switch]$WithPivot,
    [ValidateSet('Create', 'Verify', 'Both')] [string]$Mode = 'Both',
    [string]$Directory = (Join-Path $PSScriptRoot '../target/excel-check'),
    [string]$FileCheck = (Join-Path $PSScriptRoot '../target/debug/examples/file_check.exe')
)
$ErrorActionPreference = 'Stop'
$dir = [IO.Directory]::CreateDirectory($Directory).FullName
$source = Join-Path $dir 'source.xlsx'
$output = Join-Path $dir 'result.xlsx'
if ($Mode -ne 'Verify' -and ((Test-Path $source) -or (Test-Path $output))) {
    throw 'Use an empty directory for each round trip.'
}
if ($Mode -eq 'Verify' -and !(Test-Path $output)) { throw 'Missing result.xlsx' }
$excel = New-Object -ComObject Excel.Application
$book = $null
try {
    $excel.Visible = $false
    $excel.DisplayAlerts = $false
    $excel.AutomationSecurity = 3
    $excel.EnableEvents = $false
    if ($Mode -ne 'Verify') {
        $book = $excel.Workbooks.Add(-4167)
        $sheet = $book.Worksheets.Item(1)
        $sheet.Name = 'Sales'
        $sheet.Range('A1').Value2 = 'Region'
        $sheet.Range('B1').Value2 = 'Amount'
        $sheet.Range('A2').Value2 = ([string][char]0xC11C + [char]0xC6B8)
        $sheet.Range('A3').Value2 = 'Busan'
        $sheet.Range('B2').Value2 = 100.0
        $sheet.Range('B3').Value2 = 250.0
        $sheet.Range('B4').Formula = '=SUM(B2:B3)'
        $sheet.Range('B4').NumberFormat = '#,##0.00'
        $sheet.Range('A1:B1').Font.Bold = $true
        $sheet.Range('D1:E1').Merge()
        $sheet.Range('D1').Value2 = 'Report'
        $chart = $sheet.ChartObjects().Add(230, 70, 350, 210).Chart
        $chart.ChartType = 51
        $chart.SetSourceData($sheet.Range('A1:B3'))
        if ($WithPivot) {
            $cache = $book.PivotCaches().Create(1, 'Sales!R1C1:R3C2')
            $pivot = $cache.CreatePivotTable($sheet.Range('A8'), 'RegionalSales')
            $pivot.PivotFields('Region').Orientation = 1
            [void]$pivot.AddDataField($pivot.PivotFields('Amount'), 'Total amount', -4157)
            $slicer = $book.SlicerCaches.Add($pivot, 'Region')
            [void]$slicer.Slicers.Add($sheet, [Type]::Missing, 'ByRegion', 'Region', 300, 240, 140, 150)
        }
        $book.SaveAs($source, 51)
        $book.Close($false)
        $book = $null
        Write-Output "Excel $($excel.Version) created $source"
    }
    if ($Mode -eq 'Both') {
        & $FileCheck roundtrip $source $output
        if ($LASTEXITCODE -ne 0) { throw 'CellX round trip failed' }
    }
    if ($Mode -ne 'Create') {
        $book = $excel.Workbooks.Open($output, 0, $true)
        $excel.CalculateFull()
        $sheet = $book.Worksheets.Item('Sales')
        $checks = [ordered]@{
            normal_open = !$book.RepairMode
            unicode = $sheet.Range('A2').Value2 -eq ([string][char]0xC11C + [char]0xC6B8)
            edit = $sheet.Range('B2').Value2 -eq 150
            formula = $sheet.Range('B4').Formula -eq '=SUM(B2:B3)'
            value = $sheet.Range('B4').Value2 -eq 400
            format = $sheet.Range('B4').NumberFormat -eq '#,##0.00'
            bold = $sheet.Range('A1').Font.Bold
            merge = $sheet.Range('D1').MergeArea.Address() -eq '$D$1:$E$1'
            chart = $sheet.ChartObjects().Count -eq 1
        }
        if ($WithPivot) {
            $checks.pivot = $sheet.PivotTables().Count -eq 1
            $checks.slicer = $book.SlicerCaches.Count -eq 1 -and $book.SlicerCaches.Item(1).Slicers.Count -eq 1
            $checks.refreshed = $checks.pivot -and $sheet.PivotTables(1).RefreshTable() -and
                $sheet.PivotTables(1).DataBodyRange.Columns.Item(1).Cells.Item(3, 1).Value2 -eq 400
        }
        $checks | ConvertTo-Json -Compress
        foreach ($key in $checks.Keys) {
            if (!$checks[$key]) { throw "Excel round-trip assertion failed: $key" }
        }
    }
} finally {
    if ($null -ne $book) { $book.Close($false) }
    $excel.Quit()
    [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($excel)
}
