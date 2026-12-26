# Requires pwsh 7. Run against a host with explicit builtin:echo authorization.
param(
 [Parameter(Mandatory)] [string] $Bin,
 [Parameter(Mandatory)] [string] $Config,
 [Parameter(Mandatory)] [string] $Peer,
 [Parameter(Mandatory)] [string] $Output,
 [ValidateRange(1,600)] [int] $Seconds = 60,
 [ValidateRange(1,10)] [int] $Repeats = 3,
 [string[]] $Routes = @('direct','relay'),
 [int] $WindowKiB = 128
)
$ErrorActionPreference = 'Stop'
$credential = if ($env:NEKO_PASSWORD) { ConvertTo-SecureString $env:NEKO_PASSWORD -AsPlainText -Force } else {Read-Host 'Test host password' -AsSecureString}
foreach ($route in $Routes) {
  foreach ($run in 1..$Repeats) {
    foreach ($mode in 'idle','raw','one','eight','mixed','stalled') {
      $loadSeconds = if($mode -eq 'stalled') { [Math]::Min($Seconds,10) } else { $Seconds }
      foreach ($attempt in 1..3) {
        $si = [System.Diagnostics.ProcessStartInfo]::new($Bin)
        $si.UseShellExecute=$false
        $si.CreateNoWindow=$true
        $si.RedirectStandardInput=$true
        $si.RedirectStandardError=$true
        $si.RedirectStandardOutput=$true
        [void]$si.Environment.Remove('NEKO_PASSWORD')
        foreach($opt in '-c',$Config,'bench',$Peer,'--route',$route,'--load',$mode,'--seconds',"$loadSeconds",'--window-kib',"$WindowKiB") {[void]$si.ArgumentList.Add($opt)}
        $proc = [System.Diagnostics.Process]::Start($si)
        $out = $proc.StandardOutput.ReadToEndAsync()
        $err = $proc.StandardError.ReadToEndAsync()
        $proc.StandardInput.WriteLine([System.Net.NetworkCredential]::new('', $credential).Password)
        $proc.StandardInput.Close()
        $cpu=0.0
        $peak=0.0
        while (!$proc.WaitForExit(200)){
          $proc.Refresh()
          if(!$proc.HasExited){
            $cpu=$proc.TotalProcessorTime.TotalSeconds
            $peak=[Math]::Max($peak,$proc.PeakWorkingSet64 / 1MB)
          }
        }
        $rc=$proc.ExitCode
        $proc.Dispose()
        if ($rc -eq 0) {
          $item=$out.Result | ConvertFrom-Json -AsHashtable
          $item.run=$run
          $item.cpu_s=$cpu
          $item.peak_working_set_mib=$peak
          $item.attempt=$attempt
          $item.utc=[datetime]::UtcNow.ToString('O')
          $item|ConvertTo-Json -Compress|Add-Content -LiteralPath $Output -Encoding utf8NoBOM
          Write-Output "$route $run $mode OK"
          break
        }
        $failure=$err.Result.Trim()
        Add-Content -LiteralPath "$Output.errors" -Value "$route $run $mode $attempt $failure"
        if($attempt -eq 3 -or $failure -match 'login|identity|signature|corrupt|integrity'){throw $failure}
        Start-Sleep -Seconds 3
      }
    }
  }
}
