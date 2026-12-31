# Run after cargo build --locked, with the project's pnpm dev server running.
# Launches only a new process with an empty browser profile and no control token.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $root 'src-tauri\target\debug\deskpilot.exe'
$ip = [Net.IPAddress]::Loopback
$socket = [Net.Sockets.TcpListener]::new($ip, 0)
$socket.Start()
$port = $socket.LocalEndpoint.Port
$socket.Stop()
$base = "http://${ip}:$port/api/v1"
$null = Invoke-WebRequest "http://${ip}:1426/" -UseBasicParsing -TimeoutSec 3
if (-not ('CopilotSmoke.Windows' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
namespace CopilotSmoke {
    public static class Windows {
        private delegate bool Callback(IntPtr hwnd, IntPtr param);
        [DllImport("user32.dll")] private static extern bool EnumWindows(Callback callback, IntPtr param);
        [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hwnd, out int pid);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern int GetWindowText(IntPtr hwnd, StringBuilder title, int capacity);
        public static string[] Titles(int processId) {
            var names = new List<string>();
            EnumWindows((hwnd, _) => {
                int pid;
                GetWindowThreadProcessId(hwnd, out pid);
                if (pid == processId) {
                    var text = new StringBuilder(256);
                    GetWindowText(hwnd, text, text.Capacity);
                    names.Add(text.ToString());
                }
                return true;
            }, IntPtr.Zero);
            return names.ToArray();
        }
    }
}
'@
}
$temp = if ($env:DELTA_SCRATCH_DIR) { $env:DELTA_SCRATCH_DIR } else { Join-Path $root 'src-tauri\target' }
$data = Join-Path $temp "smoke-$([guid]::NewGuid())"
$null = New-Item -ItemType Directory -Path $data
@{
    homepage_url = 'about:blank'
    search_engine_template = 'https://example.test/?q={query}'
    playbooks_auto_learn = $false
} | ConvertTo-Json | Set-Content (Join-Path $data 'browser-prefs.json') -Encoding Ascii
$start = [Diagnostics.ProcessStartInfo]::new($exe)
$start.WorkingDirectory = $root
$start.UseShellExecute = $false
$start.EnvironmentVariables['CUA_DATA_DIR'] = $data
$start.EnvironmentVariables['CUA_BRIDGE_ADDR'] = "${ip}:$port"
$start.EnvironmentVariables.Remove('CUA_BRIDGE_TOKEN')
$proc = [Diagnostics.Process]::Start($start)
try {
    $ready = $false
    $until = [DateTime]::UtcNow.AddSeconds(25)
    do {
        if ($proc.HasExited) { throw "Startup failed: $($proc.ExitCode)" }
        try {
            $health = Invoke-RestMethod "$base/health" -TimeoutSec 2
            $ready = $health.ok -and !$health.control_enabled -and !$health.busy
        } catch [Net.WebException] { $ready = $false }
        $proc.Refresh()
        if ($ready -and $proc.MainWindowHandle -ne 0) { break }
        Start-Sleep -Milliseconds 200
    } while ([DateTime]::UtcNow -lt $until)
    if (!$ready -or $proc.MainWindowHandle -eq 0) { throw 'No idle bridge or main window' }
    try {
        Invoke-RestMethod "$base/cua/stop" -Method Post -TimeoutSec 2
        throw 'Unauthenticated control unexpectedly accepted'
    } catch {
        if ([int]$_.Exception.Response.StatusCode -ne 401) { throw }
    }
    $windows = @([CopilotSmoke.Windows]::Titles($proc.Id) | Where-Object { $_ -like 'DeskPilot *' })
    if ($windows.Count -ne 3) { throw "Expected three DeskPilot windows; found $($windows.Count)" }
    Write-Output 'SMOKE_OK: three native windows, isolated bridge, idle state, unauthenticated control rejected'
} finally {
    if (!$proc.HasExited) {
        $null = $proc.CloseMainWindow()
        if (!$proc.WaitForExit(8000)) {
            $proc.Kill()
            throw 'Smoke process failed to exit gracefully'
        }
    }
    $proc.Dispose()
}
