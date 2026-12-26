// Snapshot-only local transport. No paths, register access or setters cross this boundary.
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using Microsoft.Win32.SafeHandles;

// Keeps a small process small. Every snapshot leaves a few hundred kilobytes of
// strings behind, and .NET collects them only once they fill a budget that it
// derives from the size of the processor's cache.
// Used by the readers and the service, not by the fan control worker.
internal sealed class MemoryUse
{
    private const int Every = 30;
    private int snapshots;
    [DllImport("kernel32.dll")]
    private static extern IntPtr GetCurrentProcess();
    [DllImport("kernel32.dll")]
    private static extern bool SetProcessWorkingSetSize(IntPtr process, IntPtr minimum, IntPtr maximum);

    // Call once per snapshot, about once a second.
    internal void Snapshot()
    {
        if (++snapshots % Every != 0) return;
        GC.Collect();
        // Once: give back the pages only the start needed. What is used again returns.
        if (snapshots == Every) SetProcessWorkingSetSize(GetCurrentProcess(), new IntPtr(-1), new IntPtr(-1));
    }
}

internal static class BrokerTransport
{
    internal const string PipeName = "freergb-mainboard-v1";
    internal const int Limit = 262144;
    internal const int PipeBusy = 231, SnapshotWaitMs = 2000;
    // GENERIC_WRITE also grants FILE_CREATE_PIPE_INSTANCE. Deliberately omit it.
    internal const uint ClientRights = 0x00120083;
    internal static readonly string DirectoryPath = Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles), "freeRGB", "MainboardBroker");
    internal static readonly string ServicePath = Path.Combine(DirectoryPath, "freergb-mainboard-service.exe");

    [StructLayout(LayoutKind.Sequential)]
    private struct SecurityAttributes { internal int Length; internal IntPtr Descriptor; internal int Inherit; }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafePipeHandle CreateNamedPipe(string name, uint access, uint mode,
        uint instances, uint output, uint input, uint timeout, ref SecurityAttributes security);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern SafePipeHandle CreateFile(string name, uint access, uint share, IntPtr security,
        uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetNamedPipeServerProcessId(SafePipeHandle pipe, out uint process);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetNamedPipeClientProcessId(SafePipeHandle pipe, out uint process);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern IntPtr OpenProcess(uint access, bool inherit, uint process);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool QueryFullProcessImageName(IntPtr process, uint flags, StringBuilder path, ref uint size);
    [DllImport("kernel32.dll")]
    private static extern bool CloseHandle(IntPtr handle);
    [DllImport("advapi32.dll", SetLastError = true)]
    private static extern bool OpenProcessToken(IntPtr process, uint access, out IntPtr token);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CancelIoEx(SafePipeHandle handle, IntPtr overlapped);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool ReadFile(SafePipeHandle handle, IntPtr buffer, int count, IntPtr transferred, IntPtr overlapped);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool WriteFile(SafePipeHandle handle, IntPtr buffer, int count, IntPtr transferred, IntPtr overlapped);
    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool GetOverlappedResult(SafePipeHandle handle, IntPtr overlapped, out int transferred, bool wait);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr OpenSCManager(string machine, string database, uint access);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr OpenService(IntPtr manager, string name, uint access);
    [DllImport("advapi32.dll", SetLastError = true)]
    private static extern bool QueryServiceStatusEx(IntPtr service, int level, byte[] status, int size, out int needed);
    [DllImport("advapi32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern bool QueryServiceConfig(IntPtr service, IntPtr config, int size, out int needed);
    [DllImport("advapi32.dll")]
    private static extern bool CloseServiceHandle(IntPtr handle);
    [StructLayout(LayoutKind.Sequential)]
    private struct ServiceConfig
    {
        internal uint Type, Start, Error;
        internal IntPtr Image, Group;
        internal uint Tag;
        internal IntPtr Dependencies, Account, Display;
    }

    internal static bool IsServiceServer(NamedPipeClientStream pipe)
    {
        // A standard user may not query a SYSTEM process image. SCM query rights
        // bind the pipe PID to our actual registered LocalSystem service instead.
        uint pid;
        return GetNamedPipeServerProcessId(pipe.SafePipeHandle, out pid) && IsRegisteredServicePid(pid);
    }

    internal static bool IsServiceClient(NamedPipeServerStream pipe)
    {
        uint pid;
        if (!GetNamedPipeClientProcessId(pipe.SafePipeHandle, out pid) || !IsRegisteredServicePid(pid)) return false;
        // The worker is SYSTEM and can query its service parent. Verify the
        // peer token too, rather than relying on a possibly recycled SCM PID.
        IntPtr process = OpenProcess(0x1000, false, pid);
        if (process == IntPtr.Zero) return false;
        try
        {
            IntPtr token;
            if (!OpenProcessToken(process, 8, out token)) return false;
            try { using (var identity = new WindowsIdentity(token)) return identity.User.IsWellKnown(WellKnownSidType.LocalSystemSid); }
            finally { CloseHandle(token); }
        }
        finally { CloseHandle(process); }
    }

    internal static bool IsExpectedWorker(NamedPipeClientStream pipe, uint expectedPid)
    {
        uint actual;
        return expectedPid != 0 && GetNamedPipeServerProcessId(pipe.SafePipeHandle,out actual) && actual == expectedPid &&
            IsExpectedServer(pipe,Path.Combine(DirectoryPath,"freergb-mainboard.exe"));
    }

    private static bool IsRegisteredServicePid(uint pid)
    {
        IntPtr manager = OpenSCManager(null, null, 1); // CONNECT only
        if (manager == IntPtr.Zero) return false;
        try
        {
            IntPtr service = OpenService(manager, BrokerService.Name, 5); // QUERY_CONFIG | QUERY_STATUS
            if (service == IntPtr.Zero) return false;
            try
            {
                byte[] status = new byte[36]; int needed;
                if (!QueryServiceStatusEx(service, 0, status, status.Length, out needed) ||
                    BitConverter.ToUInt32(status, 4) != 4 || BitConverter.ToUInt32(status, 28) != pid) return false;
                QueryServiceConfig(service, IntPtr.Zero, 0, out needed);
                if (needed < Marshal.SizeOf(typeof(ServiceConfig)) || needed > 32768) return false;
                IntPtr buffer = Marshal.AllocHGlobal(needed);
                try
                {
                    if (!QueryServiceConfig(service, buffer, needed, out needed)) return false;
                    var config = (ServiceConfig)Marshal.PtrToStructure(buffer, typeof(ServiceConfig));
                    return config.Type == 16 &&
                        String.Equals(Marshal.PtrToStringUni(config.Account), "LocalSystem", StringComparison.OrdinalIgnoreCase) &&
                        String.Equals(Marshal.PtrToStringUni(config.Image), "\"" + ServicePath + "\"", StringComparison.OrdinalIgnoreCase);
                }
                finally { Marshal.FreeHGlobal(buffer); }
            }
            finally { CloseServiceHandle(service); }
        }
        finally { CloseServiceHandle(manager); }
    }

    internal static string CurrentProcessIdentity()
    {
        using (var process=Process.GetCurrentProcess())
            return process.Id.ToString(System.Globalization.CultureInfo.InvariantCulture)+":"+process.StartTime.ToUniversalTime().Ticks.ToString(System.Globalization.CultureInfo.InvariantCulture);
    }
    internal static bool ProcessIdentityAlive(string identity)
    {
        string[] parts=identity.Split(':'); int pid; long started;
        if (parts.Length != 2 || !Int32.TryParse(parts[0],out pid) || pid <= 0 || !Int64.TryParse(parts[1],out started) || started <= 0)
            throw new InvalidDataException("Invalid native process lifetime identity.");
        try { using (var process=Process.GetProcessById(pid)) return process.StartTime.ToUniversalTime().Ticks == started; }
        catch (ArgumentException) { return false; }
    }
    internal static string ServiceIdentity()
    {
        IntPtr manager=OpenSCManager(null,null,1);
        if (manager == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error());
        try
        {
            IntPtr service=OpenService(manager,BrokerService.Name,5);
            if (service == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error());
            try
            {
                byte[] status=new byte[36]; int needed;
                if (!QueryServiceStatusEx(service,0,status,status.Length,out needed)) throw new Win32Exception(Marshal.GetLastWin32Error());
                uint pid=BitConverter.ToUInt32(status,28);
                if (!IsRegisteredServicePid(pid)) throw new InvalidOperationException("No verified registered SYSTEM service lifetime.");
                using (var process=Process.GetProcessById(checked((int)pid)))
                    return process.Id.ToString(System.Globalization.CultureInfo.InvariantCulture)+":"+process.StartTime.ToUniversalTime().Ticks.ToString(System.Globalization.CultureInfo.InvariantCulture);
            }
            finally { CloseServiceHandle(service); }
        }
        finally { CloseServiceHandle(manager); }
    }

    // Bounded read or write. Returns the byte count; zero from a read means the
    // peer has gone. Throws TimeoutException only after the I/O has really ended.
    private static int Transfer(Stream stream, bool write, byte[] buffer, int count, int timeout)
    {
        var pipe = stream as PipeStream;
        if (pipe != null) return TransferPipe(pipe.SafePipeHandle, write, buffer, count, timeout);
        // Redirected worker output and test streams have no overlapped handle.
        Task operation = write ? stream.WriteAsync(buffer, 0, count) : stream.ReadAsync(buffer, 0, count);
        if (timeout <= 0 || !operation.Wait(timeout)) throw new TimeoutException("Broker I/O timed out.");
        return write ? count : ((Task<int>)operation).Result;
    }

    // Waits on the kernel's own completion event. PipeStream.ReadAsync reports a
    // cancellation only after a thread-pool callback has thrown and handled an
    // exception. On a busy or cold computer that took more than the one second
    // allowed here, although Windows had long ended the I/O.
    private static int TransferPipe(SafePipeHandle handle, bool write, byte[] buffer, int count, int timeout)
    {
        var done = new ManualResetEvent(false);
        IntPtr data = IntPtr.Zero, overlapped = IntPtr.Zero;
        bool pending = false;
        try
        {
            data = Marshal.AllocHGlobal(Math.Max(count, 1));
            if (write) Marshal.Copy(buffer, 0, data, count);
            overlapped = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(NativeOverlapped)));
            // The low bit keeps this completion away from the .NET completion port
            // the handle is bound to; .NET does not know this OVERLAPPED.
            var state = new NativeOverlapped { EventHandle = new IntPtr(done.SafeWaitHandle.DangerousGetHandle().ToInt64() | 1) };
            Marshal.StructureToPtr(state, overlapped, false);
            bool started = write ? WriteFile(handle, data, count, IntPtr.Zero, overlapped) : ReadFile(handle, data, count, IntPtr.Zero, overlapped);
            if (!started)
            {
                int error = Marshal.GetLastWin32Error();
                if (error != 997) return Ended(write, error); // ERROR_IO_PENDING
                pending = true;
                if (!done.WaitOne(Math.Max(timeout, 0)))
                {
                    // A closed handle has already cancelled its I/O.
                    try { CancelIoEx(handle, overlapped); } catch (ObjectDisposedException) { }
                    if (!done.WaitOne(1000)) throw new InvalidOperationException("Pipe I/O cancellation failed; stop the broker.");
                    pending = false;
                    throw new TimeoutException("Broker I/O timed out.");
                }
                pending = false;
            }
            int transferred;
            if (!GetOverlappedResult(handle, overlapped, out transferred, false)) return Ended(write, Marshal.GetLastWin32Error());
            if (write && transferred != count) throw new IOException("Incomplete pipe write.");
            if (!write) Marshal.Copy(data, buffer, 0, transferred);
            return transferred;
        }
        finally
        {
            // Windows may still write to this memory after a failed cancellation,
            // so leaking it is the only safe choice then.
            if (pending) GC.SuppressFinalize(done.SafeWaitHandle);
            else
            {
                Marshal.FreeHGlobal(overlapped);
                Marshal.FreeHGlobal(data);
                done.Dispose();
            }
        }
    }

    private static int Ended(bool write, int error)
    {
        // BROKEN_PIPE, NO_DATA, PIPE_NOT_CONNECTED: the peer has gone.
        if (!write && (error == 109 || error == 232 || error == 233)) return 0;
        throw new IOException("Pipe I/O failed.", new Win32Exception(error));
    }

    /// <summary>Hard limit for one client exchange (request, reply, acknowledgment).</summary>
    internal const int ClientDeadlineMs = 5000;

    // Serves one connected client and always leaves the instance disconnected.
    // A deadline timer disconnects even when pending I/O could not be cancelled,
    // which aborts that I/O; only a failing Disconnect (lost ownership) escapes.
    internal static void ServeClient(NamedPipeServerStream connection, Func<string> snapshot, object gate)
    {
        int finished = 0;
        TimerCallback disconnect = delegate
        {
            lock (gate)
            {
                if (Interlocked.Exchange(ref finished, 1) != 0) return;
                if (connection.IsConnected) connection.Disconnect();
            }
        };
        using (var deadline = new Timer(delegate { try { disconnect(null); } catch (Exception) { } }, null, ClientDeadlineMs, Timeout.Infinite))
        {
            try
            {
                if (ReadSnapshotRequest(connection))
                {
                    Write(connection, Encoding.UTF8.GetBytes(snapshot() + "\n"));
                    if (!ReadAcknowledgment(connection)) throw new IOException("Missing reply acknowledgment.");
                }
            }
            catch (Exception error)
            {
                if (error is OutOfMemoryException) throw;
                // Timeout, broken client, failed cancellation or deadline disconnect.
            }
        }
        // Always end disconnected, even if the deadline attempt failed.
        lock (gate) { Interlocked.Exchange(ref finished, 1); if (connection.IsConnected) connection.Disconnect(); }
    }

    internal static void Write(Stream stream, byte[] bytes)
    {
        Transfer(stream, true, bytes, bytes.Length, 2000);
    }

    internal static bool ReadAcknowledgment(Stream stream)
    {
        byte[] ack = new byte[1];
        return Transfer(stream, false, ack, 1, 2000) == 1 && ack[0] == 6;
    }

    internal static NamedPipeServerStream CreateServer(string name, SecurityIdentifier user)
    { return CreateServer(name, user, 1, true); }
    // Additional instances (first=false) are created only by this process after
    // it owns the first one; clients lack FILE_CREATE_PIPE_INSTANCE.
    internal static NamedPipeServerStream CreateServer(string name, SecurityIdentifier user, int instances, bool first)
    {
        if (instances < 1 || instances > 16) throw new ArgumentOutOfRangeException("instances");
        var acl = new PipeSecurity();
        acl.SetAccessRuleProtection(true, false);
        if (BrokerService.IsSystem()) acl.SetOwner(new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null));
        acl.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null), PipeAccessRights.FullControl, AccessControlType.Allow));
        acl.AddAccessRule(new PipeAccessRule(new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null), PipeAccessRights.FullControl, AccessControlType.Allow));
        acl.AddAccessRule(new PipeAccessRule(user, (PipeAccessRights)ClientRights, AccessControlType.Allow));
        byte[] bytes = acl.GetSecurityDescriptorBinaryForm();
        IntPtr descriptor = Marshal.AllocHGlobal(bytes.Length);
        try
        {
            Marshal.Copy(bytes, 0, descriptor, bytes.Length);
            var attributes = new SecurityAttributes { Length = Marshal.SizeOf(typeof(SecurityAttributes)), Descriptor = descriptor };
            // Duplex, overlapped, FIRST_PIPE_INSTANCE; byte mode, REJECT_REMOTE_CLIENTS.
            SafePipeHandle handle = CreateNamedPipe(@"\\.\pipe\" + name, first ? 0x40080003u : 0x40000003u, 8, (uint)instances, Limit, 32, 0, ref attributes);
            if (handle.IsInvalid) { int error = Marshal.GetLastWin32Error(); handle.Dispose(); throw new Win32Exception(error); }
            try { return new NamedPipeServerStream(PipeDirection.InOut, true, false, handle); }
            catch { handle.Dispose(); throw; }
        }
        finally { Marshal.FreeHGlobal(descriptor); }
    }

    // The snapshot pipe has one instance, and the daemon's helper and every control
    // worker read from it. A busy instance is therefore normal: wait for the next
    // turn instead of reporting a failure. Every other error ends the wait at once.
    internal static NamedPipeClientStream Connect(string name, int waitMs)
    {
        var clock = Stopwatch.StartNew();
        while (true)
        {
            try { return Connect(name); }
            catch (Win32Exception error) { if (error.NativeErrorCode != PipeBusy || clock.ElapsedMilliseconds >= waitMs) throw; }
            Thread.Sleep(10);
        }
    }

    // Another client was served or the exchange was cut off; the next one may work.
    // Rejected servers and invalid replies are not in this list.
    internal static bool IsTransient(Exception error)
    {
        var native = error as Win32Exception;
        return native != null ? native.NativeErrorCode == PipeBusy : error is TimeoutException || error is IOException;
    }

    internal static NamedPipeClientStream Connect(string name)
    {
        // Overlapped + SECURITY_SQOS_PRESENT / SECURITY_IDENTIFICATION: even a
        // rejected server must not obtain an impersonation-capable client token.
        SafePipeHandle handle = CreateFile(@"\\.\pipe\" + name, ClientRights, 0, IntPtr.Zero, 3, 0x40110000, IntPtr.Zero);
        if (handle.IsInvalid) { int error = Marshal.GetLastWin32Error(); handle.Dispose(); throw new Win32Exception(error); }
        try { return new NamedPipeClientStream(PipeDirection.InOut, true, true, handle); }
        catch { handle.Dispose(); throw; }
    }

    internal static bool IsExpectedServer(NamedPipeClientStream pipe, string expectedPath)
    {
        uint pid;
        if (!GetNamedPipeServerProcessId(pipe.SafePipeHandle, out pid)) return false;
        IntPtr process = OpenProcess(0x1000, false, pid); // QUERY_LIMITED_INFORMATION; no VM read rights.
        if (process == IntPtr.Zero) return false;
        try
        {
            uint size = 32768;
            var path = new StringBuilder((int)size);
            return QueryFullProcessImageName(process, 0, path, ref size) &&
                String.Equals(Path.GetFullPath(path.ToString()), Path.GetFullPath(expectedPath), StringComparison.OrdinalIgnoreCase);
        }
        catch (Exception error)
        {
            if (error is Win32Exception || error is InvalidOperationException || error is ArgumentException || error is OverflowException) return false;
            throw;
        }
        finally { CloseHandle(process); }
    }

    // Fixed-size command avoids unbounded ReadLine allocation, including hostile clients.
    internal static bool ReadSnapshotRequest(Stream stream)
    {
        byte[] expected = Encoding.ASCII.GetBytes("snapshot\n");
        var clock = Stopwatch.StartNew();
        for (int i = 0; i < expected.Length; i++)
        {
            byte[] value = new byte[1];
            int remaining = 2000 - checked((int)clock.ElapsedMilliseconds);
            if (Transfer(stream, false, value, 1, remaining) != 1 || value[0] != expected[i]) return false;
        }
        return true;
    }

    internal static string ReadReply(Stream stream, int timeout)
    {
        return ReadRecord(stream, timeout, Limit);
    }

    internal static string ReadRecord(Stream stream, int timeout, int limit)
    {
        if (limit < 1 || limit > Limit) throw new ArgumentOutOfRangeException("limit");
        var clock = Stopwatch.StartNew();
        using (var bytes = new MemoryStream())
        {
            byte[] buffer = new byte[1024];
            while (bytes.Length < limit)
            {
                int remaining = timeout - checked((int)clock.ElapsedMilliseconds);
                if (remaining <= 0) throw new TimeoutException("Broker reply timed out.");
                int count = Transfer(stream, false, buffer, Math.Min(buffer.Length, limit - (int)bytes.Length), remaining);
                if (count == 0) throw new EndOfStreamException();
                int newline = Array.IndexOf(buffer, (byte)10, 0, count);
                if (newline >= 0)
                {
                    if (newline != count - 1) throw new InvalidDataException("Trailing broker data.");
                    bytes.Write(buffer, 0, newline);
                    return new UTF8Encoding(false, true).GetString(bytes.ToArray());
                }
                bytes.Write(buffer, 0, count);
            }
        }
        throw new InvalidDataException("Broker reply exceeds its size limit.");
    }

    internal static string Snapshot()
    {
        // Wait plus reply stay below the daemon's 6 s deadline.
        using (NamedPipeClientStream pipe = Connect(PipeName, SnapshotWaitMs))
        {
            var owner = (SecurityIdentifier)pipe.GetAccessControl().GetOwner(typeof(SecurityIdentifier));
            if (!owner.IsWellKnown(WellKnownSidType.LocalSystemSid) || !IsServiceServer(pipe))
                throw new InvalidDataException("Pipe owner/PID does not match the registered protected LocalSystem broker.");
            // Checking the image path alone is insufficient if that path is writable.
            BrokerService.CheckProtectedPath(ServicePath);
            string directory = DirectoryPath;
            string programFiles = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);
            while (true)
            {
                BrokerService.CheckProtectedPath(directory);
                if (String.Equals(directory, programFiles, StringComparison.OrdinalIgnoreCase)) break;
                directory = Path.GetDirectoryName(directory);
                if (directory == null) throw new InvalidDataException("Invalid broker path.");
            }
            byte[] request = Encoding.ASCII.GetBytes("snapshot\n");
            Write(pipe, request);
            string reply = ReadReply(pipe, 2000);
            // Server keeps its exclusive pipe handle. Confirm receipt before disconnect.
            Write(pipe, new byte[] { 6 });
            return reply;
        }
    }
}
