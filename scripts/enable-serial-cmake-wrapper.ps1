# Prepends a native cmake.exe shim that forces serial MSBuild (/m:1) for `cmake --build`.
# llama.cpp's vulkan-shaders-gen ExternalProject races under parallel MSBuild.
# On Windows, Rust's std::process::Command::new("cmake") finds cmake.exe directly and skips cmake.bat,
# so compiling a tiny cmake.exe wrapper ensures the shim actually intercepts cmake-rs.

function Enable-SerialCmakeWrapper {
    param(
        [Parameter(Mandatory = $true)]
        [string]$RepoRoot
    )

    $wrapperDir = Join-Path $RepoRoot ".tools\veyro-cmake-wrapper"
    if (-not (Test-Path $wrapperDir)) {
        New-Item -ItemType Directory -Force -Path $wrapperDir | Out-Null
    }

    $realCmake = Join-Path $RepoRoot ".tools\cmake\bin\cmake.exe"
    $shimExe = Join-Path $wrapperDir "cmake.exe"

    # Remove legacy cmake.bat if present so there is no ambiguity.
    $legacyBat = Join-Path $wrapperDir "cmake.bat"
    if (Test-Path -LiteralPath $legacyBat) {
        Remove-Item -LiteralPath $legacyBat -Force -ErrorAction SilentlyContinue
    }

    if (-not (Test-Path -LiteralPath $shimExe)) {
        $csharp = @'
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Text;

internal static class CmakeSerialShim
{
    private static string QuoteArg(string arg)
    {
        if (arg.Length == 0) return "\"\"";
        bool needsQuote = false;
        foreach (char c in arg)
        {
            if (c == ' ' || c == '\t' || c == '"')
            {
                needsQuote = true;
                break;
            }
        }
        if (!needsQuote) return arg;

        var sb = new StringBuilder();
        sb.Append('"');
        int backslashes = 0;
        foreach (char c in arg)
        {
            if (c == '\\')
            {
                backslashes++;
            }
            else if (c == '"')
            {
                sb.Append('\\', backslashes * 2 + 1);
                sb.Append('"');
                backslashes = 0;
            }
            else
            {
                if (backslashes > 0)
                {
                    sb.Append('\\', backslashes);
                    backslashes = 0;
                }
                sb.Append(c);
            }
        }
        if (backslashes > 0) sb.Append('\\', backslashes * 2);
        sb.Append('"');
        return sb.ToString();
    }

    private static string FindRealCmake()
    {
        string selfDir = Path.GetDirectoryName(typeof(CmakeSerialShim).Assembly.Location) ?? "";
        string bundled = Path.GetFullPath(Path.Combine(selfDir, "..", "cmake", "bin", "cmake.exe"));
        if (File.Exists(bundled)) return bundled;

        string pathEnv = Environment.GetEnvironmentVariable("PATH") ?? "";
        foreach (string entry in pathEnv.Split(';'))
        {
            string trimmed = entry.Trim();
            if (trimmed.Length == 0) continue;
            if (string.Equals(Path.GetFullPath(trimmed).TrimEnd('\\'), Path.GetFullPath(selfDir).TrimEnd('\\'), StringComparison.OrdinalIgnoreCase))
                continue;
            string candidate = Path.Combine(trimmed, "cmake.exe");
            if (File.Exists(candidate)) return candidate;
        }
        return null;
    }

    private static int Main(string[] args)
    {
        string realCmake = FindRealCmake();
        if (realCmake == null)
        {
            Console.Error.WriteLine("veyro cmake shim: real cmake.exe not found");
            return 1;
        }

        bool isBuild = false;
        foreach (string a in args)
        {
            if (string.Equals(a, "--build", StringComparison.OrdinalIgnoreCase))
            {
                isBuild = true;
                break;
            }
        }

        List<string> finalArgs = new List<string>(args.Length + 6);
        if (isBuild)
        {
            bool hasMsbuildSerial = false;
            for (int i = 0; i < args.Length; i++)
            {
                string a = args[i];
                if (string.Equals(a, "--parallel", StringComparison.OrdinalIgnoreCase) || string.Equals(a, "-j", StringComparison.OrdinalIgnoreCase))
                {
                    if (i + 1 < args.Length && !args[i + 1].StartsWith("-")) i++;
                    continue;
                }
                if (a.StartsWith("--parallel=", StringComparison.OrdinalIgnoreCase))
                {
                    continue;
                }
                if (string.Equals(a, "/m:1", StringComparison.OrdinalIgnoreCase) ||
                    a.IndexOf("BuildInParallel=false", StringComparison.OrdinalIgnoreCase) >= 0)
                {
                    hasMsbuildSerial = true;
                }
                finalArgs.Add(a);
            }
            finalArgs.Add("--parallel");
            finalArgs.Add("1");
            if (!hasMsbuildSerial)
            {
                finalArgs.Add("--");
                finalArgs.Add("/m:1");
                finalArgs.Add("/p:BuildInParallel=false");
            }
        }
        else
        {
            finalArgs.AddRange(args);
        }

        var psi = new ProcessStartInfo
        {
            FileName = realCmake,
            Arguments = string.Join(" ", finalArgs.ConvertAll(QuoteArg)),
            UseShellExecute = false,
            CreateNoWindow = false,
        };
        if (isBuild)
        {
            psi.EnvironmentVariables["CMAKE_BUILD_PARALLEL_LEVEL"] = "1";
        }
        using (var proc = Process.Start(psi))
        {
            proc.WaitForExit();
            return proc.ExitCode;
        }
    }
}
'@
        Add-Type -TypeDefinition $csharp -Language CSharp -OutputAssembly $shimExe -OutputType ConsoleApplication
    }

    # Always move wrapperDir to the very front of PATH so it wins over .tools\cmake\bin\cmake.exe.
    $parts = @($env:PATH -split ';' | Where-Object {
        -not [string]::IsNullOrWhiteSpace($_) -and
        -not [string]::Equals($_.TrimEnd('\'), $wrapperDir.TrimEnd('\'), [System.StringComparison]::OrdinalIgnoreCase)
    })
    $env:PATH = (@($wrapperDir) + $parts) -join ';'
    $env:CMAKE = $shimExe
}
