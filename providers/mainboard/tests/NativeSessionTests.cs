// Private-session tests. All native operations target an in-memory port only.
using System;
using System.Collections.Generic;
using System.IO.Pipes;
using System.Security.Principal;
using System.Security.AccessControl;
using System.Text;
using System.Threading;
using System.Threading.Tasks;
using System.Web.Script.Serialization;

internal sealed class SessionPort : INativeControlPort
{
    private readonly object gate = new object();
    private readonly List<int> writes = new List<int>();
    private bool owned, seenLow;
    internal readonly ManualResetEvent Fallback = new ManualResetEvent(false);
    internal bool FailHundred;
    internal bool FailAcquire, FailRelease;
    internal Action BeforeAcquire;
    internal Action<int> AfterWrite;
    public int Floor { get; set; }
    public bool Owned { get { lock (gate) return owned; } }
    internal int[] Writes { get { lock (gate) return writes.ToArray(); } }
    public void Acquire() { lock (gate) { if (owned) throw new InvalidOperationException(); if (BeforeAcquire != null) BeforeAcquire(); owned = true; writes.Add(100); if (FailAcquire) throw new InvalidOperationException("Partial synthetic acquisition."); } }
    public void SetDuty(float percent)
    {
        lock (gate)
        {
            if (!owned || percent < Floor || percent > 100 || (FailHundred && percent == 100)) throw new InvalidOperationException();
            writes.Add((int)percent);
            if (percent < 100) seenLow = true;
            if (seenLow && percent == 100) Fallback.Set();
            if (AfterWrite != null) AfterWrite((int)percent);
        }
    }
    public void Release() { lock (gate) { if (!owned) return; if (FailRelease) throw new InvalidOperationException("Synthetic restore failed."); writes.Add(-1); owned = false; } }
}
internal static class NativeSessionTests
{
    private static NamedPipeServerStream RustFixturePipe(string name)
    {
        // Test-only full-access peer model. Production snapshot ACL is unchanged.
        var user = WindowsIdentity.GetCurrent().User;
        var acl = new PipeSecurity();
        acl.SetOwner(user); acl.SetAccessRuleProtection(true,false);
        acl.AddAccessRule(new PipeAccessRule(user,PipeAccessRights.FullControl,AccessControlType.Allow));
        return new NamedPipeServerStream(name,PipeDirection.InOut,1,PipeTransmissionMode.Byte,PipeOptions.Asynchronous,4096,4096,acl);
    }
    // Test executable only. No LHM loading, protected service, driver or hardware.
    internal static void RustChild(string name)
    {
        if (!System.Text.RegularExpressions.Regex.IsMatch(name,"^freergb-native-rust-fixture-[a-f0-9]{32}$"))
            throw new ArgumentException("Invalid synthetic interop pipe name.");
        using (var server = RustFixturePipe(name))
        {
            // Model the private SYSTEM peer's full access using this test user.
            // Tokio's generic-write open is deliberately NOT accepted by the
            // limited-rights public snapshot pipe. Never change its production ACL.
            Console.WriteLine("ready"); Console.Out.Flush();
            server.WaitForConnection();
            var timer = System.Diagnostics.Stopwatch.StartNew();
            var port = new SessionPort { Floor = 40 };
            var session = NativeControlSession.ForTest(port,delegate { return timer.ElapsedMilliseconds; });
            NativeSessionTransport.RunForTest(server,session);
            var view = session.View();
            Console.WriteLine(new JavaScriptSerializer().Serialize(new {
                state = view["state"], reason = view["reason"], duty_percent = view["duty_percent"],
                owned = port.Owned, writes = port.Writes, simulated = true, physical_write_verified = false
            }));
            Console.Out.Flush();
        }
    }
    private static readonly JavaScriptSerializer Json = new JavaScriptSerializer();
    private static void Assert(bool value, string message) { if (!value) throw new Exception(message); }
    internal static string Command(Dictionary<string, object> reply, string action, int? duty)
    {
        var value = new Dictionary<string, object> { {"session",reply["session"]}, {"ticket",reply["ticket"]}, {"sequence",(int)reply["sequence"]+1}, {"action",action} };
        if (duty.HasValue) value.Add("duty_percent",duty.Value);
        return Json.Serialize(value);
    }
    private static void Policy()
    {
        long now = 0;
        var port = new SessionPort { Floor = 40 };
        var session = NativeControlSession.ForTest(port, delegate { return now; });
        string first = Command(session.View(),"set",40);
        var reply = session.Execute(first);
        Assert((string)reply["state"] == "active" && port.Writes.Length == 2 && port.Writes[1] == 40,"Valid session command failed.");
        Assert((string)session.Execute(first)["state"] == "emergency", "Replayed command did not latch full speed.");
        Assert(port.Writes.Length == 3 && port.Writes[2] == 100 && port.Owned,"Replay fallback lost recovery ownership.");
        session.Execute(Command(reply,"set",60));
        Assert(port.Writes.Length == 3,"Terminal session accepted another write.");

        port = new SessionPort { Floor = 40 }; now = 0;
        session = NativeControlSession.ForTest(port, delegate { return now; });
        reply = session.View(); now = 251;
        Assert((string)session.Execute(Command(reply,"set",40))["reason"] == "ticket_expired", "Buffered command refreshed an expired ticket.");
        Assert(port.Writes.Length == 2 && port.Writes[1] == 100,"Expired ticket reached requested low duty.");

        port = new SessionPort { Floor = 40 }; now = 0;
        session = NativeControlSession.ForTest(port, delegate { return now; });
        now = 200; reply = session.Execute(Command(session.View(),"set",40));
        now = 999; Assert(session.Poll(),"Lease expired early.");
        now = 1000; Assert(!session.Poll() && port.Writes[2] == 100,"Lease was extended from receipt rather than ticket issue time.");

        foreach (string invalid in new[] { "{}", "[]", "{\"action\":\"set\"}", "{\"session\":\"wrong\"}" })
        {
            port = new SessionPort { Floor = 40 }; now = 0;
            session = NativeControlSession.ForTest(port, delegate { return now; });
            Assert((string)session.Execute(invalid)["state"] == "emergency","Malformed record accepted.");
        }
        for (int test = 0; test < 6; test++)
        {
            port = new SessionPort { Floor = 40 }; now = 0;
            session = NativeControlSession.ForTest(port, delegate { return now; });
            var request = (Dictionary<string,object>)Json.DeserializeObject(Command(session.View(),"set",40));
            switch (test)
            {
                case 0: request["session"] = "wrong"; break;
                case 1: request["ticket"] = "wrong"; break;
                case 2: request["sequence"] = 2; break;
                case 3: request["path"] = "not-a-native-parameter"; break;
                case 4: request["duty_percent"] = 40.5; break;
                default: request["action"] = "close"; break; // unexpected duty field
            }
            Assert((string)session.Execute(Json.Serialize(request))["state"] == "emergency" && port.Writes.Length == 2 && port.Writes[1] == 100,"Invalid capability, counter, shape or duty reached a native low write.");
        }
        port = new SessionPort { Floor = 100 }; now = 0;
        session = NativeControlSession.ForTest(port, delegate { return now; });
        Assert((string)session.Execute(Command(session.View(),"set",99))["state"] == "emergency","Pump reduction accepted.");
        Assert(Array.TrueForAll(port.Writes,delegate(int value) { return value == 100; }),"Pump received low output.");

        port = new SessionPort { Floor = 40 }; now = 0;
        session = NativeControlSession.ForTest(port, delegate { return now; });
        reply = session.Execute(Command(session.View(),"set",60));
        now = -1; session.Poll();
        Assert((string)session.View()["reason"] == "clock_fault" && port.Writes[2] == 100,"Reversed clock did not latch.");

        port = new SessionPort { Floor = 40 }; now = 0;
        session = NativeControlSession.ForTest(port, delegate { return now; });
        port.AfterWrite = delegate(int value) { if (value == 40) now = 1200; };
        reply = session.Execute(Command(session.View(),"set",40));
        Assert((string)reply["reason"] == "lease_expired_during_write" && port.Writes[2] == 100,"Slow completed write renewed an expired lease.");

        port = new SessionPort { Floor = 40 }; now = 0;
        session = NativeControlSession.ForTest(port, delegate { return now; });
        reply = session.Execute(Command(session.View(),"set",40));
        port.FailHundred = true; session.Fault("fixture_fault");
        Assert((string)session.View()["state"] == "recovery_failed" && port.Owned,"Failed fallback was hidden or released.");

        port = new SessionPort { Floor = 40 }; now = 0;
        session = NativeControlSession.ForTest(port, delegate { return now; });
        reply = session.Execute(Command(session.View(),"set",40));
        reply = session.Execute(Command(reply,"close",null));
        Assert((string)reply["state"] == "closed" && !port.Owned && port.Writes[2] == 100 && port.Writes[3] == -1,"Explicit close did not request full speed before firmware restoration.");
    }
    private static Dictionary<string, object> Read(NamedPipeClientStream pipe)
    {
        return (Dictionary<string,object>)Json.DeserializeObject(BrokerTransport.ReadRecord(pipe,3000,2048));
    }
    private static void Pipe(bool disconnect, bool oversized)
    {
        string name = "freergb-native-session-fixture-" + Guid.NewGuid().ToString("N");
        var user = WindowsIdentity.GetCurrent().User;
        var port = new SessionPort { Floor = 40 };
        var clock = System.Diagnostics.Stopwatch.StartNew();
        using (var server = BrokerTransport.CreateServer(name,user))
        {
            NativeControlSession session = null;
            var serving = Task.Run(delegate {
                server.WaitForConnection();
                session = NativeControlSession.ForTest(port,delegate { return clock.ElapsedMilliseconds; });
                NativeSessionTransport.RunForTest(server,session);
            });
            using (var client = BrokerTransport.Connect(name))
            {
                var hello = Read(client);
                Assert(!BrokerTransport.IsServiceClient(server),"Fixture client authenticated as the installed service.");
                if (oversized)
                {
                    BrokerTransport.Write(client,new byte[2048]);
                    Assert(serving.Wait(3000),"Oversized unterminated command blocked the session.");
                }
                else
                {
                    BrokerTransport.Write(client,Encoding.UTF8.GetBytes(Command(hello,"set",40)+"\n"));
                    Assert((string)Read(client)["state"] == "active","Pipe command rejected.");
                    if (disconnect) client.Dispose();
                    Assert(port.Fallback.WaitOne(1700),"Waiting for input suppressed the watchdog fallback.");
                    Assert(port.Writes[port.Writes.Length-1] == 100 && port.Owned,"Transport fault did not hold recovery ownership at full speed.");
                    if (!disconnect) Assert(!serving.IsCompleted,"Watchdog test did not act independently of the blocked input read.");
                }
            }
            Assert(serving.Wait(4000),"Native transport did not cancel/finish its pending read.");
            Assert((string)session.View()["state"] == "emergency" && port.Owned,"Transport silently restored/released after emergency.");
        }
    }
    // A read timeout must be reported even when .NET has no free I/O thread:
    // every one of them is blocked here, as on a stalled computer.
    private static void TimeoutWithoutIoThreads()
    {
        int workers, io, minWorkers, minIo;
        ThreadPool.GetMaxThreads(out workers,out io); ThreadPool.GetMinThreads(out minWorkers,out minIo);
        int limit = Math.Max(minIo,Environment.ProcessorCount);
        var user = WindowsIdentity.GetCurrent().User;
        var pipes = new List<IDisposable>();
        var release = new ManualResetEvent(false);
        var blocked = new CountdownEvent(limit);
        Assert(ThreadPool.SetMaxThreads(workers,limit),"Fixture could not limit the I/O threads.");
        try
        {
            var servers = new List<NamedPipeServerStream>(); var clients = new List<NamedPipeClientStream>();
            for (int i = 0; i <= limit; i++) // The last pair is the one under test.
            {
                string name = "freergb-native-starved-fixture-"+Guid.NewGuid().ToString("N");
                var server = BrokerTransport.CreateServer(name,user); pipes.Add(server); servers.Add(server);
                var client = BrokerTransport.Connect(name); pipes.Add(client); clients.Add(client);
                server.WaitForConnection();
            }
            for (int i = 0; i < limit; i++)
                clients[i].BeginRead(new byte[1],0,1,delegate { blocked.Signal(); release.WaitOne(); },null);
            for (int i = 0; i < limit; i++) BrokerTransport.Write(servers[i],new byte[] { 6 });
            Assert(blocked.Wait(20000),"Fixture did not block every I/O thread.");
            bool timedOut = false;
            var clock = System.Diagnostics.Stopwatch.StartNew();
            try { BrokerTransport.ReadRecord(clients[limit],100,64); } catch (TimeoutException) { timedOut = true; }
            Assert(timedOut && clock.ElapsedMilliseconds < 1000,"Blocked I/O threads delayed a pipe timeout.");
            // The cancelled read is really gone: it must not swallow the next record.
            BrokerTransport.Write(servers[limit],Encoding.ASCII.GetBytes("next\n"));
            Assert(BrokerTransport.ReadRecord(clients[limit],2000,64) == "next","A timed-out read consumed later data.");
        }
        finally
        {
            release.Set();
            foreach (var pipe in pipes) pipe.Dispose();
            ThreadPool.SetMaxThreads(workers,io);
        }
    }
    // A client that connects and leaves at once must not end the pipe server.
    private static void ClientLeavesEarly()
    {
        string name = "freergb-native-early-fixture-"+Guid.NewGuid().ToString("N");
        using (var server = BrokerTransport.CreateServer(name,WindowsIdentity.GetCurrent().User))
        {
            for (int i = 0; i < 2; i++)
            {
                var accepting = Task.Run(delegate { server.WaitForConnection(); });
                NamedPipeClientStream client = null;
                var clock = System.Diagnostics.Stopwatch.StartNew();
                while (client == null && !accepting.IsFaulted && clock.ElapsedMilliseconds < 3000)
                {
                    try { client = BrokerTransport.Connect(name); } // Busy until the server waits again.
                    catch (System.ComponentModel.Win32Exception error) { if (error.NativeErrorCode != 231) throw; Thread.Sleep(10); }
                }
                Assert(client != null,"A client that left early ended the pipe server.");
                using (client) accepting.Wait(3000);
                BrokerTransport.ServeClient(server,delegate { return "{}"; },new object());
            }
        }
    }
    internal static void Run()
    {
        TimeoutWithoutIoThreads();
        ClientLeavesEarly();
        Console.WriteLine("PASS: pipe timeout with every I/O thread blocked, pipe server survives early leavers. Synthetic only.");
        SlowStartup(2000); SlowStartup(4000); SlowStartup(-1);
        Console.WriteLine("PASS: 2/4-second initialization receipts, bounded missing greeting, single acquisition and explicit return. Synthetic only.");
        Policy(); Pipe(false,false); Pipe(true,false); Pipe(false,true);
        Client(false,false); Client(true,false); Client(false,true);
        for (int fault = 0; fault < 3; fault++) CorruptResponse(fault);
        Console.WriteLine("PASS: one-use session tickets, anti-replay/expiry, bounded real pipe input, independent input-stall watchdog, disconnect, close and failed recovery. Synthetic port only.");
    }
    private static void Client(bool stale, bool detach)
    {
        string name = "freergb-native-client-fixture-"+Guid.NewGuid().ToString("N");
        var port = new SessionPort { Floor = 40 };
        var serverClock = System.Diagnostics.Stopwatch.StartNew();
        using (var server = BrokerTransport.CreateServer(name,WindowsIdentity.GetCurrent().User))
        {
            var serving = Task.Run(delegate {
                server.WaitForConnection();
                var session = NativeControlSession.ForTest(port,delegate { return serverClock.ElapsedMilliseconds; });
                NativeSessionTransport.RunForTest(server,session);
            });
            long clientClock = 0;
            using (var client = NativeSessionClient.ForTest(BrokerTransport.Connect(name),delegate { return clientClock; }))
            {
                if (stale)
                {
                    clientClock = 201;
                    bool rejected = false;
                    try { client.SetDuty(40); } catch (InvalidOperationException) { rejected = true; }
                    Assert(rejected,"Client sent an expired local ticket.");
                }
                else
                {
                    var receipt = client.SetDuty(40);
                    Assert(receipt.State == "active" && receipt.DutyPercent == 40 && receipt.Owned,"Typed native client did not match its response.");
                    if (detach) client.Dispose();
                    else Assert(client.Close().State == "closed","Typed native close failed.");
                }
            }
            Assert(serving.Wait(4000),"Native client cancellation did not finish the session.");
            if (stale || detach) Assert(port.Owned && port.Writes[port.Writes.Length-1] == 100,"Client error silently released emergency ownership.");
            else Assert(!port.Owned && port.Writes[port.Writes.Length-1] == -1,"Valid typed close did not restore firmware.");
        }
    }
    private static void SlowStartup(int delayMs)
    {
        string name = "freergb-native-startup-fixture-"+Guid.NewGuid().ToString("N");
        var port = new SessionPort { Floor = 40 };
        using (var server = BrokerTransport.CreateServer(name,WindowsIdentity.GetCurrent().User))
        {
            NativeControlSession session = null;
            var serving = Task.Run(delegate {
                server.WaitForConnection();
                if (delayMs < 0) {
                    // Never acknowledge: wait for the bounded client timeout/EOF.
                    try {
                        BrokerTransport.ReadRecord(server,8000,2048);
                        throw new Exception("Unexpected command before greeting.");
                    } catch (System.IO.EndOfStreamException) { }
                    return;
                }
                Thread.Sleep(delayMs); // LHM/init scheduling before acquisition.
                var timer = System.Diagnostics.Stopwatch.StartNew();
                session = NativeControlSession.ForTest(port,delegate { return timer.ElapsedMilliseconds; });
                NativeSessionTransport.RunForTest(server,session);
            });
            bool timedOut = false;
            try {
                using (var client = NativeSessionClient.ForTest(BrokerTransport.Connect(name),delegate { return 0; })) {
                    Assert(client.Last.State == "active","Slow initialization failed.");
                    Assert(client.Close().State == "closed","Slow startup lost explicit return.");
                }
            } catch (TimeoutException) { timedOut = true; }
            Assert(timedOut == (delayMs < 0),"Startup budget did not bound missing greeting.");
            Assert(serving.Wait(3000),"Startup fixture did not finish.");
            Assert(delayMs < 0 ? port.Writes.Length == 0 : port.Writes.Length == 3 && !port.Owned,
                "Startup retried acquisition or failed to return the channel.");
        }
    }
    private static void CorruptResponse(int fault)
    {
        string name = "freergb-native-response-fixture-"+Guid.NewGuid().ToString("N");
        var port = new SessionPort { Floor = 40 };
        using (var server = BrokerTransport.CreateServer(name,WindowsIdentity.GetCurrent().User))
        {
            var serving = Task.Run(delegate {
                server.WaitForConnection();
                var session = NativeControlSession.ForTest(port,delegate { return 0; });
                try
                {
                    BrokerTransport.Write(server,Encoding.UTF8.GetBytes(Json.Serialize(session.View())+"\n"));
                    var reply = session.Execute(BrokerTransport.ReadRecord(server,2000,2048));
                    if (fault == 0) reply["session"] = new string('0',32);
                    else if (fault == 1) reply["sequence"] = 2;
                    else reply["duty_percent"] = 60;
                    BrokerTransport.Write(server,Encoding.UTF8.GetBytes(Json.Serialize(reply)+"\n"));
                    BrokerTransport.ReadRecord(server,2000,2048);
                }
                catch (System.IO.EndOfStreamException) { }
                finally { session.Fault("fixture_peer_error"); }
            });
            using (var client = NativeSessionClient.ForTest(BrokerTransport.Connect(name),delegate { return 0; }))
            {
                bool rejected = false;
                try { client.SetDuty(40); } catch (System.IO.InvalidDataException) { rejected = true; }
                Assert(rejected,"Native client trusted a changed session/counter/duty response.");
            }
            Assert(serving.Wait(4000) && port.Fallback.WaitOne(0),"Rejected response did not close the pipe and force fallback.");
        }
    }
}
