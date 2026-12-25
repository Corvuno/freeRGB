// Read-only public sensor service plus administrator-authorized fixed100 probe.
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Reflection;
using System.Security.AccessControl;
using System.Security.Principal;
using System.ServiceProcess;
using System.Text;
using System.Threading;
using Microsoft.Win32;
using TimeoutException = System.TimeoutException;

internal sealed class BrokerService : ServiceBase
{
    private readonly ManualResetEvent stop = new ManualResetEvent(false);
    private readonly BrokerCache cache = new BrokerCache();
    private readonly object gate = new object();
    private NamedPipeServerStream pipe;
    private Process worker;
    private Thread readerThread, pipeThread;
    private NativeProbeJob pendingProbe;
    private NativeControlBroker controlBroker;
    // Hardware access starts only once this is set, for the reader and saved curves alike.
    private readonly ManualResetEvent hardwareAllowed = new ManualResetEvent(false);
    private readonly HardwareStartGuard startGuard = HardwareStartGuard.Protected();
    private volatile bool readerAnswered;
#if BROKER_INSTALLER
    private BackgroundCooling background;
    private readonly object backgroundGate = new object();
    // (Re)start saved background curves; used at start and after reconfiguration.
    private void StartBackground()
    {
        lock (backgroundGate)
        {
            if (background != null) { background.Dispose(); background = null; }
            if (stop.WaitOne(0)) return;
            var next = new BackgroundCooling();
            NativeControlBroker.SuspendBackground = next.Suspend;
            NativeControlBroker.ResumeBackground = next.Resume;
            NativeControlBroker.PauseBackground = next.PauseAll;
            NativeControlBroker.QuietBackground = next.Quiet;
            NativeControlBroker.BackgroundPaused = delegate { return next.Paused; };
            next.Start();
            background = next;
        }
    }
#endif
    protected override void OnCustomCommand(int command)
    {
        if (command == 129)
        {
#if BROKER_INSTALLER
            MainboardMaintenance.Drain(
                delegate { lock (backgroundGate) { if (background != null) { background.Dispose(); background = null; } } },
                delegate { return MainboardMaintenance.Service(controlBroker); },
                delegate { if (hardwareAllowed.WaitOne(0)) StartBackground(); });
#else
            MainboardMaintenance.Service(controlBroker);
#endif
            return;
        }
#if BROKER_INSTALLER
        if (command == 130) { if (hardwareAllowed.WaitOne(0)) StartBackground(); return; }
#endif
        if (command != 128) throw new InvalidOperationException("Unsupported service command.");
        lock (gate)
        {
            if (stop.WaitOne(0) || pendingProbe != null) throw new InvalidOperationException("Probe admission unavailable.");
            pendingProbe=NativeProbeJob.Claim();
        }
    }
    internal const string Name = "freeRGBMainboard";
    internal static readonly string RuntimePath = Path.Combine(BrokerTransport.DirectoryPath, "library");

    internal static bool IsSystem()
    {
        using (WindowsIdentity identity = WindowsIdentity.GetCurrent()) return identity.User.IsWellKnown(WellKnownSidType.LocalSystemSid);
    }

    internal static void CheckProtectedPath(string path)
    {
        if ((File.GetAttributes(path) & FileAttributes.ReparsePoint) != 0) throw new InvalidOperationException("Reparse points are not permitted in the broker installation.");
        bool directory = Directory.Exists(path);
        FileSystemSecurity acl = directory ? (FileSystemSecurity)Directory.GetAccessControl(path) : File.GetAccessControl(path);
        var system = new SecurityIdentifier(WellKnownSidType.LocalSystemSid, null);
        var admins = new SecurityIdentifier(WellKnownSidType.BuiltinAdministratorsSid, null);
        var installer = (SecurityIdentifier)new NTAccount(@"NT SERVICE\TrustedInstaller").Translate(typeof(SecurityIdentifier));
        var owner = (SecurityIdentifier)acl.GetOwner(typeof(SecurityIdentifier));
        if (!owner.Equals(system) && !owner.Equals(admins) && !owner.Equals(installer)) throw new InvalidOperationException("Untrusted broker file owner.");
        const FileSystemRights writes = FileSystemRights.Write | FileSystemRights.Delete | FileSystemRights.DeleteSubdirectoriesAndFiles | FileSystemRights.ChangePermissions | FileSystemRights.TakeOwnership;
        foreach (FileSystemAccessRule rule in acl.GetAccessRules(true, true, typeof(SecurityIdentifier)))
        {
            if (rule.AccessControlType != AccessControlType.Allow || (rule.PropagationFlags & PropagationFlags.InheritOnly) != 0 || (rule.FileSystemRights & writes) == 0) continue;
            if (!rule.IdentityReference.Equals(system) && !rule.IdentityReference.Equals(admins) && !rule.IdentityReference.Equals(installer)) throw new InvalidOperationException("Broker installation permits unprivileged modification.");
        }
    }

    internal static void CheckInstallation(bool child)
    {
        string expected = child ? Path.Combine(BrokerTransport.DirectoryPath, "freergb-mainboard.exe") : BrokerTransport.ServicePath;
        if (!IsSystem() || !String.Equals(Path.GetFullPath(Assembly.GetExecutingAssembly().Location), expected, StringComparison.OrdinalIgnoreCase))
            throw new InvalidOperationException("Broker requires LocalSystem and its fixed protected installation path.");
        string current = BrokerTransport.DirectoryPath;
        string programFiles = Environment.GetFolderPath(Environment.SpecialFolder.ProgramFiles);
        while (true)
        {
            CheckProtectedPath(current);
            if (String.Equals(current, programFiles, StringComparison.OrdinalIgnoreCase)) break;
            current = Path.GetDirectoryName(current);
            if (current == null) throw new InvalidOperationException("Invalid broker path.");
        }
        CheckTree(BrokerTransport.DirectoryPath);
        if (!File.Exists(Path.Combine(RuntimePath, "LibreHardwareMonitorLib.dll"))) throw new FileNotFoundException("Protected LHM runtime is missing.");
    }
    private static void CheckTree(string directory)
    {
        CheckProtectedPath(directory);
        foreach (string file in Directory.GetFiles(directory)) CheckProtectedPath(file);
        foreach (string child in Directory.GetDirectories(directory)) CheckTree(child);
    }

    private static void BeforeStart()
    {
#if BROKER_FIXTURE_FAIL_START
        throw new InvalidOperationException("Intentional SCM acceptance failure; must restore the previous version.");
#endif
    }
    protected override void OnStart(string[] args)
    {
        BeforeStart();
        CheckInstallation(false);
        // Owner comes only from the administrator-protected service registry key.
        SecurityIdentifier user;
        using (RegistryKey key = Registry.LocalMachine.OpenSubKey(@"SYSTEM\CurrentControlSet\Services\" + Name + @"\Parameters"))
        {
            string sid = key == null ? null : key.GetValue("AllowedUserSid") as string;
            if (sid == null || (!sid.StartsWith("S-1-5-21-", StringComparison.Ordinal) && !sid.StartsWith("S-1-12-1-", StringComparison.Ordinal))) throw new InvalidOperationException("Broker owner SID is missing.");
            user = new SecurityIdentifier(sid);
        }
        // Claim the name before starting hardware. A pre-existing pipe fails closed.
        pipe = BrokerTransport.CreateServer(BrokerTransport.PipeName, user);
        controlBroker = new NativeControlBroker(user);
        MainboardMaintenance.Publish();
#if BROKER_INSTALLER
        // Saved curves run from boot without a GUI; each worker reserves its own
        // journal entry, so orphans from a previous crash block until recovered.
        new Thread(delegate() { if (WaitHandle.WaitAny(new WaitHandle[] { stop, hardwareAllowed }) == 1 && !stop.WaitOne(5000)) StartBackground(); }) { IsBackground = true, Name = "freeRGB background cooling start" }.Start();
#endif
        readerThread = new Thread(ReadHardware) { IsBackground = true, Name = "freeRGB motherboard reader supervisor" };
        pipeThread = new Thread(Serve) { IsBackground = true, Name = "freeRGB motherboard snapshot server" };
        readerThread.Start(); pipeThread.Start();
    }

    // Redirected stdout is a synchronous handle, so the read timeout alone may
    // never fire; killing the worker ends the read (EOF). The caller's catch then
    // stores "reader failed" instead of leaving the cache at "starting".
    internal static string ReadWorkerReply(Process child, int timeout)
    {
        TimerCallback kill = delegate { try { child.Kill(); } catch (InvalidOperationException) { } catch (System.ComponentModel.Win32Exception) { } };
        try
        {
            using (new Timer(kill, null, timeout + 2000, Timeout.Infinite))
                return BrokerTransport.ReadReply(child.StandardOutput.BaseStream, timeout);
        }
        catch (Exception) { kill(null); throw; }
    }

    // Waits out the boot phase, then records the attempt on disk. Returns false
    // when the service must not touch the hardware in this run.
    private bool AdmitHardware()
    {
        string refusal = null;
#if !BROKER_FIXTURE_CLIENT_AUTH
        if (PortableComputer.Detect()) refusal = BrokerCache.Reply("no_supported_hardware", PortableComputer.Message);
#endif
        if (refusal == null)
        {
            if (stop.WaitOne(HardwareStartGuard.SettleDelay())) return false;
            if (startGuard.Begin()) { hardwareAllowed.Set(); return true; }
            refusal = BrokerCache.Failure(HardwareStartGuard.BlockedMessage);
        }
        do
        {
            cache.Store(refusal, BrokerCache.Now);
            lock (gate)
                if (pendingProbe != null)
                {
                    pendingProbe.Complete(BrokerCache.Failure("Motherboard access is switched off; diagnostic was not dispatched."));
                    pendingProbe = null;
                }
        } while (!stop.WaitOne(2000));
        return false;
    }

    private void ReadHardware()
    {
        if (!AdmitHardware()) return;
        var running = Stopwatch.StartNew();
        int failures = 0;
        var memory = new MemoryUse();
        while (!stop.WaitOne(0))
        {
            try
            {
                var start = new ProcessStartInfo(Path.Combine(BrokerTransport.DirectoryPath, "freergb-mainboard.exe"), "--direct-protected-library") {
                    UseShellExecute = false, CreateNoWindow = true, RedirectStandardInput = true, RedirectStandardOutput = true,
                    WorkingDirectory = Environment.GetFolderPath(Environment.SpecialFolder.System), StandardOutputEncoding = new UTF8Encoding(false, true)
                };
                using (var child = new Process { StartInfo = start })
                {
                    lock (gate) { if (stop.WaitOne(0)) return; child.Start(); worker = child; }
                    try
                    {
                        bool first = true;
                        while (!stop.WaitOne(0))
                        {
                            long began = BrokerCache.Now;
                            child.StandardInput.WriteLine("snapshot"); child.StandardInput.Flush();
                            cache.Store(ReadWorkerReply(child, first ? 30000 : 6000), began);
#if BROKER_FIXTURE_CLIENT_AUTH
                            if (first)
                            {
                                using (var proof = BrokerTransport.Connect("freergb-native-auth-fixture-" + child.Id))
                                {
                                    var owner = (SecurityIdentifier)proof.GetAccessControl().GetOwner(typeof(SecurityIdentifier));
                                    if (!owner.IsWellKnown(WellKnownSidType.LocalSystemSid) || !BrokerTransport.IsExpectedWorker(proof,(uint)child.Id))
                                        throw new InvalidOperationException("Synthetic worker identity failed.");
                                    BrokerTransport.Write(proof,Encoding.ASCII.GetBytes("snapshot\n"));
                                    if (BrokerTransport.ReadReply(proof,2000) != "authenticated") throw new InvalidOperationException("Registered service client authentication failed.");
                                    BrokerTransport.Write(proof,new byte[] { 6 });
                                }
                            }
#endif
                            memory.Snapshot();
                            first = false;
                            readerAnswered = true;
                            failures = 0;
                            if (running.ElapsedMilliseconds >= HardwareStartGuard.ProvenMs) startGuard.Complete();
                            NativeProbeJob probe;
                            lock (gate) { probe=pendingProbe; pendingProbe=null; }
                            if (probe != null)
                            {
                                if (stop.WaitOne(0))
                                {
                                    probe.Complete(BrokerCache.Failure("Service stopping; diagnostic was not dispatched."));
                                    return;
                                }
                                try
                                {
                                    if (probe.Expired) throw new InvalidOperationException("Probe expired before dispatch; no write permitted.");
                                    child.StandardInput.WriteLine("probe100 "+probe.ControlId); child.StandardInput.Flush();
                                    probe.Complete(BrokerTransport.ReadReply(child.StandardOutput.BaseStream,6000));
                                }
                                catch (Exception error)
                                {
                                    probe.Complete(BrokerCache.Failure("Fixed100 diagnostic failed: "+error.GetType().Name));
                                    throw;
                                }
                            }
                            if (stop.WaitOne(1000)) return;
                        }
                    }
                    finally
                    {
                        lock (gate) { if (!child.HasExited) child.Kill(); child.WaitForExit(2000); worker = null; }
                    }
                }
            }
            catch (Exception error)
            {
                if (error is OutOfMemoryException) throw;
                cache.Store(BrokerCache.Failure("Isolated motherboard reader failed (" + error.GetType().Name + ")."), BrokerCache.Now);
            }
            if (running.ElapsedMilliseconds >= HardwareStartGuard.ProvenMs) startGuard.Complete();
            // Every restart probes the hardware again, so repeated failures back off.
            if (stop.WaitOne(HardwareStartGuard.RetryDelay(++failures))) return;
        }
    }

    private void Serve()
    {
        try
        {
            while (!stop.WaitOne(0))
            {
                NamedPipeServerStream connection;
                lock (gate) { connection = pipe; }
                connection.WaitForConnection();
                // One bounded exchange per client; it always ends disconnected, so a
                // stuck or vanished client can never keep the single instance busy
                // (owner acceptance 2026-11-05: ERROR_PIPE_BUSY after setup).
                // Retain the FIRST_PIPE_INSTANCE handle across all clients; otherwise a
                // disconnect/recreate gap would allow pipe-name takeover or false collisions.
                BrokerTransport.ServeClient(connection, cache.Read, gate);
                if (stop.WaitOne(0)) return;
            }
        }
        catch (Exception error)
        {
            if (error is OutOfMemoryException) throw;
            // Lost pipe ownership or unexpected transport failure: release the name
            // first (a dead server must not leave clients ERROR_PIPE_BUSY), then stop;
            // never serve under a weaker ACL.
            lock (gate) { try { if (pipe != null) pipe.Dispose(); } catch (Exception) { } }
            try { Stop(); } catch (Exception) { }
        }
    }

    // An orderly end proves the machine still worked, unless the very first
    // hardware access never came back.
    private void FinishStart() { if (readerAnswered) startGuard.Complete(); }
    protected override void OnShutdown() { FinishStart(); }
    protected override void OnStop()
    {
        FinishStart();
        // Close admission first. Let a bounded in-flight diagnostic finish its
        // verified return/journal clear instead of killing it mid-reservation.
        RequestAdditionalTime(45000);
        stop.Set();
#if BROKER_INSTALLER
        // Background channels return to firmware (explicit close) before the
        // reader stops, so a terminated worker's journal can still be resolved.
        lock (backgroundGate) { if (background != null) { background.Dispose(); background = null; } }
#endif
        // Close private session admission and attempt explicit native return
        // while the reader can still resolve a terminated worker's journal.
        if (controlBroker != null) controlBroker.Dispose();
        lock (gate)
        {
            if (pipe != null) pipe.Dispose();
            if (pendingProbe != null)
            {
                pendingProbe.Complete(BrokerCache.Failure("Service stopping; diagnostic was not dispatched."));
                pendingProbe = null;
            }
        }
        if (readerThread != null && readerThread != Thread.CurrentThread && !readerThread.Join(18000))
        {
            // A hung native call is not verified release. Preserve its journal;
            // later recovery/maintenance must inspect it and cannot claim success.
            lock (gate)
            {
                try { if (worker != null && !worker.HasExited) worker.Kill(); }
                catch (InvalidOperationException) { }
            }
            readerThread.Join(2000);
        }
        if (pipeThread != null && pipeThread != Thread.CurrentThread) pipeThread.Join(3000);
    }

    private static int Main(string[] args)
    {
#if BROKER_INSTALLER
        if (args.Length > 0 && args[0] == "--authorize-control") return MainboardMaintenance.AuthorizeControl(args);
        if (args.Length > 0 && args[0] == "--configure-cooling") return MainboardMaintenance.ConfigureCooling(args);
        if (args.Length != 0) return BrokerDeployment.Dispatch(args);
#else
        if (args.Length != 0) return 2;
#endif
        using (var service = new BrokerService { ServiceName = Name, CanStop = true, CanShutdown = true, AutoLog = true }) ServiceBase.Run(service);
        return 0;
    }
}
