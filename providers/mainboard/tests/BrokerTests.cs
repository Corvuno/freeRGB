// Runs without service registration, elevation, LHM, drivers or hardware access.
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.IO.Pipes;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;

internal static class BrokerTests
{
    private static void Assert(bool value, string message) { if (!value) throw new Exception(message); }
    private static void Reject(Action action, string message)
    {
        try { action(); } catch (ArgumentException) { return; } catch (InvalidOperationException) { return; } catch (InvalidDataException) { return; }
        throw new Exception(message);
    }
    private const string Sample = "{\"version\":1,\"status\":\"ready\",\"message\":\"fixture\",\"hardware\":[{\"id\":\"board\",\"name\":\"Fixture\",\"sensors\":[{\"id\":\"temp\",\"name\":\"Fixture\",\"kind\":\"temperature\",\"value\":42,\"age_ms\":500,\"control_available\":false}]}]}";
    private static Dictionary<string, object> Sensor(string reply)
    {
        var root = (Dictionary<string, object>)new JavaScriptSerializer().DeserializeObject(reply);
        var hardware = (Dictionary<string, object>)((object[])root["hardware"])[0];
        return (Dictionary<string, object>)((object[])hardware["sensors"])[0];
    }
    private static void CacheTests()
    {
        var cache = new BrokerCache();
        Assert(cache.Read().Contains("faulted"), "Uninitialized cache must not be ready.");
        cache.Store(Sample, BrokerCache.Now - Stopwatch.Frequency * 2);
        var sensor = Sensor(cache.Read());
        Assert(Convert.ToInt64(sensor["age_ms"]) >= 2500 && Object.Equals(sensor["value"], 42), "Relaying must preserve sample age.");
        cache.Store(Sample.Replace("500,", "4900,"), BrokerCache.Now - Stopwatch.Frequency);
        Assert(Sensor(cache.Read())["value"] == null, "Expired upstream sample must become unavailable.");
        cache.Store(Sample, BrokerCache.Now - Stopwatch.Frequency * 6);
        Assert(cache.Read().Contains("expired"), "Expired cache must fail closed.");
        long acquired = (long)(BrokerCache.Now * 1000.0 / Stopwatch.Frequency) - 3000;
        string shared = Sample.Replace("\"age_ms\":500", "\"acquired_ms\":" + acquired + ",\"age_ms\":3000");
        cache.Store(shared, BrokerCache.Now - Stopwatch.Frequency * 3);
        sensor = Sensor(cache.Read());
        Assert(Convert.ToInt64(sensor["age_ms"]) >= 3000 && Convert.ToInt64(sensor["age_ms"]) < 4000 && Object.Equals(sensor["value"],42),"Slow acquisition latency was counted twice.");
        Assert(Convert.ToInt64(sensor["acquired_ms"]) == acquired,"Cache changed shared acquisition identity.");
        Reject(delegate { cache.Store(shared.Replace(acquired.ToString(),(acquired + 100000).ToString()),BrokerCache.Now); },"Future shared acquisition accepted.");
        Reject(delegate { cache.Store(Sample.Replace("500,", "-1,"), BrokerCache.Now); }, "Negative ages accepted.");
        Reject(delegate { cache.Store(Sample.Replace("500,", "0.5,"), BrokerCache.Now); }, "Fractional ages accepted.");
        Reject(delegate { cache.Store(Sample.Replace("\"version\":1", "\"version\":2"), BrokerCache.Now); }, "Unsupported protocol accepted.");
        Reject(delegate { cache.Store(Sample.Replace("ready", "arbitrary"), BrokerCache.Now); }, "Unknown status accepted.");
        Reject(delegate { cache.Store(Sample, BrokerCache.Now + Stopwatch.Frequency * 10); }, "Future timestamp accepted.");
        Reject(delegate { cache.Store(new String('x', BrokerTransport.Limit), BrokerCache.Now); }, "Oversize snapshot accepted.");
    }
    // As many sensors as a real PC with an RGB board, CPU and GPU reports.
    private static void MemoryTests()
    {
        var sensors = new StringBuilder();
        for (int i = 0; i < 300; i++)
            sensors.Append(i == 0 ? "" : ",").Append("{\"id\":\"/lpc/nct6799d/0/temperature/" + i + "\",\"name\":\"Temperature #" + i +
                "\",\"kind\":\"temperature\",\"value\":42.5,\"age_ms\":10,\"control_available\":false}");
        string snapshot = "{\"version\":1,\"status\":\"ready\",\"message\":\"fixture\",\"hardware\":[{\"id\":\"board\",\"name\":\"Fixture\",\"sensors\":[" + sensors + "]}]}";
        var sizes = new long[2];
        for (int run = 0; run < 2; run++)
        {
            var cache = new BrokerCache();
            var memory = new MemoryUse();
            GC.Collect();
            for (int i = 0; i < 120; i++)
            {
                cache.Store(snapshot, BrokerCache.Now);
                cache.Read();
                if (run == 1) memory.Snapshot();
            }
            sizes[run] = Process.GetCurrentProcess().PrivateMemorySize64 / 1024;
            Console.WriteLine("Two minutes of snapshots " + (run == 0 ? "without" : "with") + " MemoryUse: " + sizes[run] + " KiB committed, " +
                Process.GetCurrentProcess().WorkingSet64 / 1024 + " KiB working set, " + GC.GetTotalMemory(false) / 1024 + " KiB managed");
        }
        Assert(GC.GetTotalMemory(true) < 8 * 1024 * 1024, "Snapshots pile up in memory.");
    }
    private static void RequestTests()
    {
        foreach (string bad in new[] { "set\n", "snapshot\r\n", "snapshotX", "", "load C:\\evil.dll\n" })
            using (var bytes = new MemoryStream(Encoding.UTF8.GetBytes(bad)))
                Assert(!BrokerTransport.ReadSnapshotRequest(bytes), "Unexpected broker command accepted.");
        using (var bytes = new MemoryStream(Encoding.UTF8.GetBytes("snapshot\n"))) Assert(BrokerTransport.ReadSnapshotRequest(bytes), "Snapshot command rejected.");
        using (var bytes = new MemoryStream(Encoding.UTF8.GetBytes("{}\nextra"))) Reject(delegate { BrokerTransport.ReadReply(bytes, 100); }, "Trailing reply bytes accepted.");
        using (var bytes = new MemoryStream(new byte[BrokerTransport.Limit])) Reject(delegate { BrokerTransport.ReadReply(bytes, 1000); }, "Unterminated oversize reply accepted.");
        using (var bytes = new MemoryStream(new byte[] { 0xff, 10 }))
        {
            bool rejected = false;
            try { BrokerTransport.ReadReply(bytes, 100); } catch (DecoderFallbackException) { rejected = true; }
            Assert(rejected, "Invalid UTF-8 accepted.");
        }
    }
    private static void PipeTests()
    {
        SecurityIdentifier user;
        using (var identity = WindowsIdentity.GetCurrent()) user = identity.User;
        string name = "freergb-broker-test-" + Guid.NewGuid().ToString("N");
        using (var server = BrokerTransport.CreateServer(name, user))
        {
            bool duplicateRejected = false;
            try { using (BrokerTransport.CreateServer(name, user)) { } } catch (Win32Exception) { duplicateRejected = true; }
            Assert(duplicateRejected, "Pre-existing pipe name not rejected.");
            bool found = false;
            foreach (PipeAccessRule rule in server.GetAccessControl().GetAccessRules(true, true, typeof(SecurityIdentifier)))
            {
                Assert(!rule.IdentityReference.Equals(new SecurityIdentifier(WellKnownSidType.WorldSid, null)), "Everyone access present.");
                Assert(!rule.IdentityReference.Equals(new SecurityIdentifier(WellKnownSidType.AnonymousSid, null)), "Anonymous access present.");
                if (rule.IdentityReference.Equals(user))
                {
                    found = true;
                    Assert(((uint)rule.PipeAccessRights & 4) == 0, "Client can create pipe instances.");
                    Assert(((uint)rule.PipeAccessRights & BrokerTransport.ClientRights) == BrokerTransport.ClientRights, "Required client rights missing.");
                }
            }
            Assert(found, "Client SID missing from pipe ACL.");
            Task serving = Task.Run(delegate
            {
                server.WaitForConnection();
                Assert(BrokerTransport.ReadSnapshotRequest(server), "Pipe request rejected.");
                server.RunAsClient(delegate
                {
                    using (var identity = WindowsIdentity.GetCurrent())
                        Assert(identity.ImpersonationLevel == TokenImpersonationLevel.Identification, "Client allowed a stronger impersonation token.");
                });
                byte[] response = Encoding.UTF8.GetBytes(Sample + "\n");
                server.Write(response, 0, response.Length);
            });
            using (var client = BrokerTransport.Connect(name))
            {
                Assert(!BrokerTransport.IsExpectedServer(client, BrokerTransport.ServicePath), "Spoofed production server trusted.");
                Assert(!BrokerTransport.IsServiceServer(client), "Fixture PID was trusted as a registered SYSTEM service.");
                Assert(BrokerTransport.IsExpectedServer(client, Process.GetCurrentProcess().MainModule.FileName), "Actual fixture identity not recognized.");
                byte[] request = Encoding.ASCII.GetBytes("snapshot\n"); client.Write(request, 0, request.Length);
                Assert(BrokerTransport.ReadReply(client, 2000) == Sample, "Pipe response altered.");
            }
            Assert(serving.Wait(3000), "Pipe server did not finish.");
        }
        using (var server = BrokerTransport.CreateServer(name, user))
        {
            Task serving = Task.Run(delegate
            {
                server.WaitForConnection();
                var clock = Stopwatch.StartNew(); bool timeout = false;
                try { BrokerTransport.ReadSnapshotRequest(server); } catch (TimeoutException) { timeout = true; }
                Assert(timeout && clock.ElapsedMilliseconds < 3500, "Silent client request not bounded.");
            });
            using (var client = BrokerTransport.Connect(name)) Assert(serving.Wait(4000), "Silent client test stalled.");
        }
        using (var server = BrokerTransport.CreateServer(name, user))
        {
            Task serving = Task.Run(delegate { server.WaitForConnection(); Thread.Sleep(500); });
            using (var client = BrokerTransport.Connect(name))
            {
                bool timeout = false;
                try { BrokerTransport.ReadReply(client, 100); } catch (TimeoutException) { timeout = true; }
                Assert(timeout, "Silent server reply not bounded.");
            }
            Assert(serving.Wait(2000), "Silent server test stalled.");
        }
        // Keep one server handle through successful and timed-out clients. No name gap.
        using (var server = BrokerTransport.CreateServer(name, user))
        {
            Task serving = Task.Run(delegate
            {
                for (int i = 0; i < 3; i++)
                {
                    server.WaitForConnection();
                    if (i == 1)
                    {
                        bool timeout = false;
                        try { BrokerTransport.ReadSnapshotRequest(server); } catch (TimeoutException) { timeout = true; }
                        Assert(timeout, "Silent middle client did not time out.");
                    }
                    else
                    {
                        Assert(BrokerTransport.ReadSnapshotRequest(server), "Reconnected request rejected.");
                        BrokerTransport.Write(server, Encoding.UTF8.GetBytes(Sample + "\n"));
                        Assert(BrokerTransport.ReadAcknowledgment(server), "Missing receipt acknowledgment.");
                    }
                    server.Disconnect();
                }
            });
            for (int i = 0; i < 3; i++)
            {
                NamedPipeClientStream connected = null;
                var clock = Stopwatch.StartNew();
                while (connected == null && clock.ElapsedMilliseconds < 4000)
                {
                    try { connected = BrokerTransport.Connect(name); }
                    catch (Win32Exception error) { if (error.NativeErrorCode != 231) throw; Thread.Sleep(10); }
                }
                Assert(connected != null, "Reconnection failed.");
                using (var client = connected)
                {
                    if (i == 1) Thread.Sleep(2300);
                    else
                    {
                        BrokerTransport.Write(client, Encoding.ASCII.GetBytes("snapshot\n"));
                        Assert(BrokerTransport.ReadReply(client, 2000) == Sample, "Reconnected response lost.");
                        BrokerTransport.Write(client, new byte[] { 6 });
                    }
                }
            }
            Assert(serving.Wait(4000), "Persistent server did not finish.");
        }
        // The daemon's helper and a fan control worker ask at the same time: both must
        // get their reply, and a pipe that stays busy must still fail in time.
        using (var server = BrokerTransport.CreateServer(name, user))
        {
            const int clients = 3, requests = 20;
            object gate = new object();
            Task serving = Task.Run(delegate
            {
                for (int i = 0; i < clients * requests; i++) { server.WaitForConnection(); BrokerTransport.ServeClient(server, delegate { Thread.Sleep(5); return Sample; }, gate); }
            });
            var asking = new Task[clients];
            for (int c = 0; c < clients; c++)
                asking[c] = Task.Run(delegate
                {
                    for (int i = 0; i < requests; i++)
                        using (var client = BrokerTransport.Connect(name, 5000))
                        {
                            BrokerTransport.Write(client, Encoding.ASCII.GetBytes("snapshot\n"));
                            Assert(BrokerTransport.ReadReply(client, 2000) == Sample, "Competing client got no reply.");
                            BrokerTransport.Write(client, new byte[] { 6 });
                        }
                });
            Assert(Task.WaitAll(asking, 30000), "Competing clients did not finish.");
            Assert(serving.Wait(4000), "Server of competing clients did not finish.");
        }
        using (var server = BrokerTransport.CreateServer(name, user))
        using (var holder = BrokerTransport.Connect(name))
        {
            var clock = Stopwatch.StartNew(); Exception refused = null;
            try { using (BrokerTransport.Connect(name, 300)) { } } catch (Win32Exception error) { refused = error; }
            Assert(refused != null && BrokerTransport.IsTransient(refused), "Busy pipe was not reported as busy.");
            Assert(clock.ElapsedMilliseconds >= 290 && clock.ElapsedMilliseconds < 2000, "Wait for a busy pipe not bounded.");
        }
        {
            var clock = Stopwatch.StartNew(); Exception missing = null;
            try { using (BrokerTransport.Connect(name, 3000)) { } } catch (Win32Exception error) { missing = error; }
            Assert(missing != null && !BrokerTransport.IsTransient(missing) && clock.ElapsedMilliseconds < 1000, "Missing pipe must fail at once.");
            Assert(!BrokerTransport.IsTransient(new InvalidDataException()), "An invalid reply must not count as transient.");
        }
        // A client that takes its reply but never acknowledges and never closes
        // must not keep the single instance busy: the next client gets in.
        using (var server = BrokerTransport.CreateServer(name, user))
        {
            object gate = new object();
            Task serving = Task.Run(delegate
            {
                for (int i = 0; i < 2; i++) { server.WaitForConnection(); BrokerTransport.ServeClient(server, delegate { return Sample; }, gate); }
            });
            var stuck = BrokerTransport.Connect(name);
            BrokerTransport.Write(stuck, Encoding.ASCII.GetBytes("snapshot\n"));
            Assert(BrokerTransport.ReadReply(stuck, 2000) == Sample, "Stuck client got no reply.");
            NamedPipeClientStream next = null;
            var clock = Stopwatch.StartNew();
            while (next == null && clock.ElapsedMilliseconds < BrokerTransport.ClientDeadlineMs + 3000)
            {
                try { next = BrokerTransport.Connect(name); }
                catch (Win32Exception error) { if (error.NativeErrorCode != 231) throw; Thread.Sleep(20); }
            }
            Assert(next != null, "Stuck client kept the broker pipe busy.");
            using (next)
            {
                BrokerTransport.Write(next, Encoding.ASCII.GetBytes("snapshot\n"));
                Assert(BrokerTransport.ReadReply(next, 2000) == Sample, "Client after a stuck one got no reply.");
                BrokerTransport.Write(next, new byte[] { 6 });
            }
            stuck.Dispose();
            Assert(serving.Wait(4000), "Supervised server did not finish.");
        }
    }
    // A protected worker that never answers must end in "reader failed", never
    // leave the cache at "starting" (owner acceptance 2026-11-05).
    private static void SilentWorkerTests()
    {
        var start = new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName, "--silent-worker") {
            UseShellExecute = false, CreateNoWindow = true, RedirectStandardInput = true, RedirectStandardOutput = true };
        var cache = new BrokerCache();
        Assert(cache.Read().Contains("starting"), "Fresh cache must report starting.");
        using (var child = Process.Start(start))
        {
            var clock = Stopwatch.StartNew(); bool failed = false;
            try { child.StandardInput.WriteLine("snapshot"); child.StandardInput.Flush(); BrokerService.ReadWorkerReply(child, 500); }
            catch (Exception) { failed = true; cache.Store(BrokerCache.Failure("Isolated motherboard reader failed (fixture)."), BrokerCache.Now); }
            Assert(failed && clock.ElapsedMilliseconds < 6000, "Silent worker read was not bounded.");
            Assert(child.WaitForExit(3000), "Silent worker was not killed.");
        }
        Assert(cache.Read().Contains("reader failed") && !cache.Read().Contains("starting"), "Silent worker left the reader starting.");
    }
    // Item 8: a slow CPU sensor (1.8 s per update) must not stretch every reply;
    // the motherboard is updated on every snapshot, the CPU about every second snapshot,
    // and a fast GPU keeps its per-snapshot cadence.
    private static void CadenceTests()
    {
        var cadence = new UpdateCadence();
        long now = 0, longest = 0; int boardUpdates = 0, cpuUpdates = 0, gpuUpdates = 0;
        for (int snapshot = 0; snapshot < 30; snapshot++)
        {
            long reply = 0;
            Assert(cadence.Due("/motherboard", true, now), "Motherboard must be updated on every snapshot.");
            cadence.Record("/motherboard", now, 120); reply += 120; boardUpdates++;
            if (cadence.Due("/amdcpu/0", false, now + reply)) { cadence.Record("/amdcpu/0", now + reply, 1800); reply += 1800; cpuUpdates++; }
            if (cadence.Due("/gpu-amd/5", false, now + reply)) { cadence.Record("/gpu-amd/5", now + reply, 40); reply += 40; gpuUpdates++; }
            longest = Math.Max(longest, reply);
            Assert(cadence.AgeMs("/amdcpu/0", now + reply) <= 4500, "Reused CPU values grew too old: " + cadence.AgeMs("/amdcpu/0", now + reply));
            now += reply + 1000; // broker waits 1 s between snapshots
        }
        Assert(boardUpdates == 30 && gpuUpdates == 30, "Fast hardware lost its per-snapshot cadence.");
        Assert(cpuUpdates >= 12 && cpuUpdates <= 16, "Slow CPU was not sampled on its own cadence: " + cpuUpdates);
        Assert(longest < 6000, "A snapshot exceeded the broker steady deadline.");
        Assert(cadence.IntervalMs("/amdcpu/0") == UpdateCadence.MaximumIntervalMs && cadence.IntervalMs("/gpu-amd/5") == UpdateCadence.MinimumIntervalMs, "Interval scaling wrong.");
        var slow = cadence.Slow();
        Assert(slow.Count == 1 && slow[0].Key == "/amdcpu/0" && slow[0].Value == 1800, "Slow hardware not reported.");
    }
    // One SMBIOS structure: type, length, handle, data, then its strings.
    private static byte[] Firmware(params byte[] chassis)
    {
        var table = new List<byte> { 1, 6, 0, 0, 1, 2, (byte)'A', 0, (byte)'B', 0, 0 };
        foreach (byte type in chassis) table.AddRange(new byte[] { 3, 6, 1, 0, 0, type, 0, 0 });
        table.AddRange(new byte[] { 127, 4, 2, 0, 0, 0 });
        var raw = new List<byte> { 0, 3, 4, 0 };
        raw.AddRange(BitConverter.GetBytes(table.Count)); raw.AddRange(table);
        return raw.ToArray();
    }
    private static void PortableTests()
    {
        var parsed = PortableComputer.Chassis(Firmware(3, 0x80 | 10));
        Assert(parsed.Count == 2 && parsed[0] == 3 && parsed[1] == 10, "Chassis types misread.");
        byte[] whole = Firmware(10);
        for (int length = 0; length < whole.Length; length++)
        {
            var cut = new byte[length]; Array.Copy(whole, cut, length);
            PortableComputer.Chassis(cut); // Truncated firmware data must never throw.
        }
        foreach (int type in new[] { 8, 9, 10, 11, 14, 30, 31, 32 })
            Assert(PortableComputer.IsPortable(new[] { type }, 1), "Portable chassis admitted: " + type);
        Assert(PortableComputer.IsPortable(new[] { 3 }, 2) && PortableComputer.IsPortable(new[] { 3 }, 8), "Mobile platform role admitted.");
        Assert(PortableComputer.IsPortable(new int[0], 0) && PortableComputer.IsPortable(new[] { 2 }, 0), "Unknown computer admitted.");
        Assert(!PortableComputer.IsPortable(new[] { 3 }, 1) && !PortableComputer.IsPortable(new int[0], 1) && !PortableComputer.IsPortable(new[] { 7 }, 0), "Desktop refused.");
        PortableComputer.Detect();
    }
    private static void StartGuardTests()
    {
        string directory = Path.Combine(Path.GetTempPath(), "freergb-start-guard-" + Guid.NewGuid().ToString("N"));
        Assert(!new HardwareStartGuard(directory).Begin(), "Access admitted without a durable marker.");
        Directory.CreateDirectory(directory);
        try
        {
            var survived = new HardwareStartGuard(directory);
            Assert(survived.Begin(), "First start refused.");
            survived.Complete();
            Assert(new HardwareStartGuard(directory).Begin(), "Start after a clean run refused.");
            // The machine froze: nobody called Complete.
            Assert(!new HardwareStartGuard(directory).Begin(), "Hardware touched again after a freeze.");
            var later = new HardwareStartGuard(directory);
            Assert(later.Blocked && !later.Begin(), "Block did not last.");
            later.Complete();
            Assert(later.Blocked, "A refused run cleared the block.");
            later.Reset();
            Assert(later.Begin(), "Setup could not allow another attempt.");
        }
        finally { Directory.Delete(directory, true); }
        Assert(HardwareStartGuard.SettleDelay(0) == 90000 && HardwareStartGuard.SettleDelay(60000) == 30000 && HardwareStartGuard.SettleDelay(90000) == 0, "Boot delay wrong.");
        Assert(HardwareStartGuard.RetryDelay(1) == 5000 && HardwareStartGuard.RetryDelay(2) == 5000 && HardwareStartGuard.RetryDelay(3) == 10000 && HardwareStartGuard.RetryDelay(1000) == 300000, "Reader restarts are not bounded.");
    }
    private static int Main(string[] args)
    {
        if (args.Length == 1 && args[0] == "--silent-worker") { Thread.Sleep(30000); return 0; }
        PortableTests(); StartGuardTests(); CacheTests(); MemoryTests(); SilentWorkerTests(); CadenceTests(); RequestTests(); PipeTests();
        Reject(delegate { BrokerService.CheckInstallation(true); }, "Unprotected worker startup accepted.");
        Reject(delegate { NativeProbeJob.Claim(); }, "Unprotected hardware diagnostic admission accepted.");
        Reject(delegate { NativeControl.CreateProtected(new object(), false); }, "Unprotected native control factory accepted.");
        Reject(delegate { NativeControlSession.CreateProtected(null,null,null); }, "Unprotected native session factory accepted.");
        Reject(delegate { NativeSessionTransport.RunProtected(null, null,null,null); }, "Unprotected native transport accepted.");
        Reject(delegate { NativeControlJournal.CreateProtected(); }, "Unprotected native journal factory accepted.");
        Reject(delegate { JournaledNativeControl.CreateProtected(null,null); }, "Unprotected journaled port accepted.");
        Reject(delegate { NativeSessionClient.CreateProtected(null,0); }, "Unprotected native session client accepted.");
        Assert(typeof(NativeControl).GetMethod("ForTest", System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.NonPublic) == null, "Test-only native control factory leaked into production compilation.");
        Assert(typeof(NativeControlSession).GetMethod("ForTest", System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.NonPublic) == null && typeof(NativeSessionTransport).GetMethod("RunForTest", System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.NonPublic) == null,"Native session test entry leaked into production compilation.");
        Assert(typeof(NativeControlJournal).GetMethod("ForTest",System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.NonPublic) == null,"Test-directory journal factory leaked into production compilation.");
        Assert(typeof(NativeSessionClient).GetMethod("ForTest",System.Reflection.BindingFlags.Static | System.Reflection.BindingFlags.NonPublic) == null,"Native client test factory leaked into production compilation.");
        string temporary = Path.GetTempFileName();
        try { Reject(delegate { BrokerService.CheckProtectedPath(temporary); }, "User-writable broker payload accepted."); }
        finally { File.Delete(temporary); }
        Console.WriteLine("PASS: broker ACL, identity, exclusive pipe ownership, bounded commands/replies, cache age and protected-worker guard. No hardware or service installation.");
        return 0;
    }
}
