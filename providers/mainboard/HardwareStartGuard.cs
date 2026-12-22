// Keeps motherboard access from ever locking a user out of Windows.
//
// LHM looks for Super I/O chips by writing unlock sequences to fixed ports
// (0x2E/0x4E) without knowing what is behind them. On laptops that is usually
// the embedded controller, so portable computers never get that far. On every
// other machine a marker on disk covers the first minutes of access: if Windows
// went down before the marker was cleared, the next start leaves the hardware
// alone until Setup is run again.
using System;
using System.Collections.Generic;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;

internal static class PortableComputer
{
    internal const string Message = "Motherboard access is switched off on laptops, tablets and computers whose type is unknown, because looking for fan chips there can freeze Windows. Lighting is not affected.";
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern uint GetSystemFirmwareTable(uint provider, uint table, byte[] buffer, uint size);
    [DllImport("powrprof.dll")]
    private static extern int PowerDeterminePlatformRoleEx(uint version);

    // Reads firmware tables that Windows already holds; no driver, no port access.
    internal static bool Detect()
    {
        var chassis = new List<int>();
        int role = 0;
        try
        {
            const uint rsmb = 0x52534D42; // 'RSMB'
            uint size = GetSystemFirmwareTable(rsmb, 0, null, 0);
            if (size > 0 && size <= 1024 * 1024)
            {
                var raw = new byte[size];
                if (GetSystemFirmwareTable(rsmb, 0, raw, size) == size) chassis = Chassis(raw);
            }
        }
        catch (EntryPointNotFoundException) { }
        try { role = PowerDeterminePlatformRoleEx(2); }
        catch (EntryPointNotFoundException) { } catch (DllNotFoundException) { }
        return IsPortable(chassis, role);
    }

    // Chassis types from a RawSMBIOSData block: 8 header bytes, then structures.
    internal static List<int> Chassis(byte[] raw)
    {
        var types = new List<int>();
        if (raw == null || raw.Length < 8) return types;
        long end = Math.Min(raw.Length, 8L + BitConverter.ToUInt32(raw, 4));
        long at = 8;
        while (at + 4 <= end)
        {
            int length = raw[at + 1];
            if (length < 4 || at + length > end) break;
            if (raw[at] == 127) break;
            if (raw[at] == 3 && length > 5) types.Add(raw[at + 5] & 0x7F);
            at += length;
            while (at + 1 < end && (raw[at] != 0 || raw[at + 1] != 0)) at++;
            at += 2;
        }
        return types;
    }

    // role: POWER_PLATFORM_ROLE (0 unspecified, 2 mobile, 8 slate).
    internal static bool IsPortable(ICollection<int> chassis, int role)
    {
        if (role == 2 || role == 8) return true;
        bool known = role != 0;
        foreach (int type in chassis)
        {
            // Portable, Laptop, Notebook, Hand Held, Sub Notebook, Tablet, Convertible, Detachable.
            if (type == 8 || type == 9 || type == 10 || type == 11 || type == 14 || type == 30 || type == 31 || type == 32) return true;
            if (type > 2) known = true; // 1 = Other, 2 = Unknown.
        }
        return !known;
    }
}

internal sealed class HardwareStartGuard
{
    internal const string BlockedMessage = "Windows did not shut down properly right after motherboard access started, so freeRGB leaves the motherboard alone. Run freeRGB Setup again with motherboard support selected to retry. Lighting is not affected.";
    // Right after boot the user gets time to sign in and switch things off.
    internal const long SettleMs = 90000;
    internal const long ProvenMs = 300000;
    [DllImport("kernel32.dll")]
    private static extern ulong GetTickCount64();

    private readonly string directory;
    private bool open;
    internal HardwareStartGuard(string directory) { this.directory = directory; }
    private string PendingPath { get { return Path.Combine(directory, "mainboard-start-pending.json"); } }
    private string BlockedPath { get { return Path.Combine(directory, "mainboard-start-blocked.json"); } }

    internal static HardwareStartGuard Protected()
    {
        return new HardwareStartGuard(Path.GetDirectoryName(BrokerTransport.DirectoryPath));
    }
    internal static int SettleDelay() { return SettleDelay(GetTickCount64()); }
    internal static int SettleDelay(ulong uptime) { return uptime >= (ulong)SettleMs ? 0 : (int)((ulong)SettleMs - uptime); }

    internal bool Blocked { get { return File.Exists(BlockedPath); } }

    /// <summary>Records on disk that access starts now. False: do not touch the hardware.</summary>
    internal bool Begin()
    {
        try
        {
            if (Blocked) return false;
            if (File.Exists(PendingPath)) { File.Move(PendingPath, BlockedPath); return false; }
            byte[] bytes = Encoding.UTF8.GetBytes("{\"version\":1,\"started_utc\":\"" + DateTime.UtcNow.ToString("o") + "\"}");
            using (var file = new FileStream(PendingPath, FileMode.CreateNew, FileAccess.Write, FileShare.None, 4096, FileOptions.WriteThrough))
            {
                file.Write(bytes, 0, bytes.Length);
                file.Flush(true);
            }
            open = true;
            return true;
        }
        // Without a durable marker a freeze would repeat on every start.
        catch (IOException) { return false; }
        catch (UnauthorizedAccessException) { return false; }
    }

    /// <summary>The system survived, or is shutting down in an orderly way.</summary>
    internal void Complete()
    {
        if (!open) return;
        try { File.Delete(PendingPath); open = false; }
        catch (IOException) { } catch (UnauthorizedAccessException) { }
    }

    /// <summary>Only Setup: the user asked for another attempt or removed the service.</summary>
    internal void Reset()
    {
        File.Delete(PendingPath);
        File.Delete(BlockedPath);
    }

    /// <summary>Pause before the reader is started again: 5 s twice, then doubling up to 5 min.</summary>
    internal static int RetryDelay(int failures)
    {
        return failures <= 2 ? 5000 : Math.Min(300000, 5000 << Math.Min(failures - 2, 6));
    }
}
