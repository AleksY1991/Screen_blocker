#Requires -Version 5.1
# The one build command. Builds the Windows release, embeds its Explorer icon
# and puts it in dist\, the project's one output folder. dist\screen-blocker.exe
# is replaced on every build, also while the app is running from it.
# target\ is only cargo's cache: nothing in it is meant to be run.
[CmdletBinding()]
param(
    [ValidatePattern('^[A-Za-z0-9_-]+\.exe$')]
    [string] $OutputName = 'screen-blocker.exe'
)

$ErrorActionPreference = 'Stop'

if (-not ('ScreenBlockerResources' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.IO;
using System.Runtime.InteropServices;

public static class ScreenBlockerResources
{
    private const int Icon = 3;
    private const int RawData = 10;
    private const int IconGroup = 14;

    [DllImport("kernel32.dll", EntryPoint = "BeginUpdateResourceW", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr BeginUpdateResource(string path, bool deleteExistingResources);

    [DllImport("kernel32.dll", EntryPoint = "UpdateResourceW", SetLastError = true)]
    private static extern bool UpdateResource(
        IntPtr handle, IntPtr type, IntPtr name, ushort language, byte[] data, uint size);

    [DllImport("kernel32.dll", EntryPoint = "EndUpdateResourceW", SetLastError = true)]
    private static extern bool EndUpdateResource(IntPtr handle, bool discard);

    private static void Add(IntPtr handle, int type, int id, byte[] data)
    {
        if (!UpdateResource(handle, (IntPtr)type, (IntPtr)id, 0, data, (uint)data.Length))
            throw new Win32Exception(Marshal.GetLastWin32Error());
    }

    public static void Apply(string exePath, string iconPath, string licensePath)
    {
        using (var icon = new BinaryReader(File.OpenRead(iconPath)))
        using (var directory = new MemoryStream())
        using (var group = new BinaryWriter(directory))
        {
            if (icon.ReadUInt16() != 0 || icon.ReadUInt16() != 1)
                throw new InvalidDataException("Expected a Windows .ico file.");
            ushort frames = icon.ReadUInt16();
            if (frames == 0)
                throw new InvalidDataException("The icon contains no images.");

            IntPtr handle = BeginUpdateResource(exePath, false);
            if (handle == IntPtr.Zero)
                throw new Win32Exception(Marshal.GetLastWin32Error());

            bool commit = false;
            try
            {
                group.Write((ushort)0);
                group.Write((ushort)1);
                group.Write(frames);
                for (int id = 1; id <= frames; id++)
                {
                    // ICO entries end in a file offset. PE group entries use a resource ID.
                    group.Write(icon.ReadBytes(8));
                    int size = icon.ReadInt32();
                    uint offset = icon.ReadUInt32();
                    long nextEntry = icon.BaseStream.Position;
                    icon.BaseStream.Position = offset;
                    byte[] frame = icon.ReadBytes(size);
                    if (frame.Length != size)
                        throw new InvalidDataException("An icon image is truncated.");
                    Add(handle, Icon, id, frame);
                    icon.BaseStream.Position = nextEntry;
                    group.Write(size);
                    group.Write((ushort)id);
                }
                Add(handle, IconGroup, 1, directory.ToArray());
                Add(handle, RawData, 1, File.ReadAllBytes(licensePath));
                commit = true;
            }
            finally
            {
                if (!EndUpdateResource(handle, !commit) && commit)
                    throw new Win32Exception(Marshal.GetLastWin32Error());
            }
        }
    }
}
'@
}

Push-Location -LiteralPath $PSScriptRoot
try {
    # Cargo reports progress on stderr. Windows PowerShell turns redirected
    # stderr lines into errors; they must not stop the build. The exit code decides.
    $ErrorActionPreference = 'Continue'
    cargo build --release --locked -p screen-blocker --target-dir target
    $ErrorActionPreference = 'Stop'
    if ($LASTEXITCODE -ne 0) {
        throw "Cargo build failed with exit code $LASTEXITCODE."
    }

    $dist = Join-Path $PSScriptRoot 'dist'
    New-Item -ItemType Directory -Path $dist -Force | Out-Null
    $staged = Join-Path $dist "screen-blocker-$([guid]::NewGuid().ToString('N')).tmp"
    $destination = Join-Path $dist $OutputName

    # An exe that was running when an earlier build replaced it waits here
    # until that run has ended. Clear out the ones that have.
    $replaced = Join-Path $PSScriptRoot 'target\replaced'
    if (Test-Path -LiteralPath $replaced) {
        foreach ($old in Get-ChildItem -LiteralPath $replaced -File) {
            try { [System.IO.File]::Delete($old.FullName) } catch { }
        }
    }

    try {
        Copy-Item -LiteralPath 'target\release\screen-blocker.exe' -Destination $staged
        [ScreenBlockerResources]::Apply(
            $staged,
            (Join-Path $PSScriptRoot 'assets\screen-blocker.ico'),
            (Join-Path $PSScriptRoot 'assets\lucide-license.txt')
        )

        # Windows will not overwrite or delete an exe that is running, but it
        # lets one be moved. So the old exe steps aside first, and dist ends up
        # with the new build whether or not the app is running.
        $aside = $null
        if (Test-Path -LiteralPath $destination) {
            New-Item -ItemType Directory -Path $replaced -Force | Out-Null
            $aside = Join-Path $replaced "screen-blocker-$([guid]::NewGuid().ToString('N')).exe"
            [System.IO.File]::Move($destination, $aside)
        }
        try {
            [System.IO.File]::Move($staged, $destination)
        }
        catch {
            if ($aside) {
                [System.IO.File]::Move($aside, $destination)
            }
            throw
        }
        $stillRunning = $false
        if ($aside) {
            try { [System.IO.File]::Delete($aside) } catch { $stillRunning = $true }
        }
        Write-Output $destination
        if ($stillRunning) {
            Write-Warning "Screen Blocker is still running the previous build. Quit it from the tray and start $destination to use this one."
        }
    }
    finally {
        if (Test-Path -LiteralPath $staged) {
            Remove-Item -LiteralPath $staged
        }
    }
}
finally {
    Pop-Location
}
