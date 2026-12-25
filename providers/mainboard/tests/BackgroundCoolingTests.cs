// Background controller core: curve parity with Rust, RPM plausibility, strict
// configuration validation and controller steps. Fake sessions; no hardware.
using System;
using System.Collections.Generic;
using System.IO;
using System.Web.Script.Serialization;

internal sealed class FakeBackgroundSession : IBackgroundSession
{
    public string State { get; set; }
    public string Reason { get; set; }
    public string Warning { get; set; }
    public double? Temperature { get; set; }
    public double? Rpm { get; set; }
    public long AgeMs { get; set; }
    internal readonly List<int> Duties = new List<int>();
    internal bool Closed;
    public void SetDuty(int duty) { Duties.Add(duty); }
    public void Close() { Closed = true; }
}

internal static class BackgroundCoolingTests
{
    private static void Assert(bool value, string message) { if (!value) throw new Exception(message); }
    private static void Reject(Action action, string message)
    {
        try { action(); } catch (InvalidDataException) { return; } catch (ArgumentException) { return; } catch (InvalidOperationException) { return; }
        throw new Exception(message);
    }
    internal static void Run(string repository)
    {
        Vectors(Path.Combine(repository,"crates","freergb-control","tests","fixtures","curve_vectors.json"));
        Plausibility();
        Configuration();
        Controller();
        Quiet();
        MaintenanceDrain();
        Console.WriteLine("PASS: background curve parity with Rust vectors, RPM plausibility, strict protected configuration and controller floors/faults. Synthetic only.");
    }
    // Quiet mode may lower a curve, never a floor, a pump or an emergency.
    private static void Quiet()
    {
        long now = 0;
        var quiet = new BackgroundQuiet(delegate { return now; });
        // 30 C: 40%, 70 C: 100%.
        var fan = new BackgroundChannelController(BackgroundChannelConfig.ParseAll(Config(Channel("",40,"verified","fan")))[0],quiet);
        var high = new BackgroundChannelController(BackgroundChannelConfig.ParseAll(Config(Channel("",60,"verified","fan")))[0],quiet);
        var pump = new BackgroundChannelController(BackgroundChannelConfig.ParseAll(Config(Channel(",\"pump_unlocked\":true",40,"unrestricted","pump")))[0],quiet);
        var session = new FakeBackgroundSession { State = "active", Temperature = 50, Rpm = 900, AgeMs = 100 };
        Func<BackgroundChannelController,int> step = delegate(BackgroundChannelController c) { Assert(c.Step(session,now),"Quiet mode ended a session."); return c.Duty; };
        Assert(step(fan) == 70 && step(high) == 80,"The curve changed without quiet mode.");
        quiet.Set(true);
        Assert(step(fan) == 40 && step(high) == 60,"Quiet mode did not slow a fan to its own floor.");
        Assert(step(pump) == 70,"Quiet mode slowed a pump.");
        now += BackgroundQuiet.LeaseMs - 1;
        Assert(step(fan) == 40,"The lease ended early.");
        now += 1;
        Assert(step(fan) == 70,"An unrenewed lease still holds the fan.");
        // A failed or old reading asks for 100%.
        quiet.Set(true);
        session.AgeMs = 5000;
        Assert(step(fan) == 100,"Quiet mode held back a fan with an old reading.");
        session.AgeMs = 100; session.Temperature = null;
        Assert(step(fan) == 100,"Quiet mode held back a fan without a sensor.");
        session.Temperature = 50;
        quiet.Set(false);
        Assert(step(fan) == 70,"Quiet mode did not end when asked to.");
        // Heat ends it for every channel, and cooling down does not bring it back.
        string flat = Channel("",40,"verified","fan").Replace("\"duty_percent\":100","\"duty_percent\":60");
        var warm = new BackgroundChannelController(BackgroundChannelConfig.ParseAll(Config(flat))[0],quiet);
        quiet.Set(true);
        session.Temperature = 79.9;
        Assert(step(warm) == 40,"Quiet mode ended below the limit.");
        session.Temperature = 80;
        Assert(step(warm) == 60 && !quiet.Holds,"Quiet mode survived its temperature limit.");
        session.Temperature = 50;
        Assert(step(warm) > 40,"Quiet mode came back by itself.");
        // A low critical temperature lowers the limit.
        string cool = flat.Replace("\"critical_c\":85","\"critical_c\":75");
        var early = new BackgroundChannelController(BackgroundChannelConfig.ParseAll(Config(cool))[0],quiet);
        quiet.Set(true);
        session.Temperature = 70;
        Assert(step(early) == 60 && !quiet.Holds,"Quiet mode ignored a low critical temperature.");
    }
    // D6: an active background curve must not refuse the installer drain.
    private static void MaintenanceDrain()
    {
        var order = new List<string>();
        bool ok = MainboardMaintenance.Drain(delegate { order.Add("stop"); }, delegate { order.Add("drain"); return true; }, delegate { order.Add("restart"); });
        Assert(ok && String.Join(",", order.ToArray()) == "stop,drain", "Background must stop before the drain and stay off after success.");
        order.Clear();
        ok = MainboardMaintenance.Drain(delegate { order.Add("stop"); }, delegate { order.Add("drain"); return false; }, delegate { order.Add("restart"); });
        Assert(!ok && String.Join(",", order.ToArray()) == "stop,drain,restart", "A refused drain must restart background curves.");
        order.Clear();
        Reject(delegate { MainboardMaintenance.Drain(delegate { order.Add("stop"); }, delegate { throw new InvalidOperationException("admission"); }, delegate { order.Add("restart"); }); }, "Drain fault swallowed.");
        Assert(String.Join(",", order.ToArray()) == "stop,restart", "A faulted drain must restart background curves.");
    }
    private static double D(object raw) { return Convert.ToDouble(raw,System.Globalization.CultureInfo.InvariantCulture); }
    private static void Vectors(string path)
    {
        var document = (Dictionary<string,object>)new JavaScriptSerializer().DeserializeObject(File.ReadAllText(path));
        var curve = (Dictionary<string,object>)document["curve"];
        var points = (object[])curve["points"];
        var t = new double[points.Length]; var d = new double[points.Length];
        for (int i = 0; i < points.Length; i++) { var p = (Dictionary<string,object>)points[i]; t[i] = D(p["temperature_c"]); d[i] = D(p["duty_percent"]); }
        var evaluator = new BackgroundCurve(t,d,D(curve["minimum_percent"]),D(curve["critical_c"]),D(curve["hysteresis_c"]));
        foreach (Dictionary<string,object> step in (object[])document["steps"])
        {
            double? temperature = step["temperature_c"] == null ? (double?)null : D(step["temperature_c"]);
            double duty = evaluator.Update(temperature,Convert.ToInt64(step["age_ms"]));
            Assert(Math.Abs(duty - D(step["duty_percent"])) < 1e-3,"C# curve diverges from the shared Rust vectors at " + new JavaScriptSerializer().Serialize(step));
        }
        var rated = (Dictionary<string,object>)document["rate_curve"];
        var rp = (object[])rated["points"];
        var rt = new double[rp.Length]; var rd = new double[rp.Length];
        for (int i = 0; i < rp.Length; i++) { var p = (Dictionary<string,object>)rp[i]; rt[i] = D(p["temperature_c"]); rd[i] = D(p["duty_percent"]); }
        var limited = new BackgroundCurve(rt,rd,D(rated["minimum_percent"]),D(rated["critical_c"]),D(rated["hysteresis_c"]),D(rated["max_rise_percent_per_s"]),D(rated["max_fall_percent_per_s"]));
        foreach (Dictionary<string,object> step in (object[])document["rate_steps"])
        {
            double? temperature = step["temperature_c"] == null ? (double?)null : D(step["temperature_c"]);
            double duty = limited.UpdateAt(temperature,Convert.ToInt64(step["age_ms"]),Convert.ToInt64(step["now_ms"]));
            Assert(Math.Abs(duty - D(step["duty_percent"])) < 1e-3,"C# step limits diverge from the shared Rust vectors at " + new JavaScriptSerializer().Serialize(step));
        }
        Reject(delegate { new BackgroundCurve(rt,rd,25,85,0,0.5,null); },"Step limit below 1%/s accepted.");
    }
    private static void Plausibility()
    {
        var p = new RpmPlausibility(new[] { 50, 70, 100 }, new[] { 800.0, 1100.0, 1500.0 });
        Assert(p.Expected(60) == 950 && p.Expected(40) == null && p.Expected(100) == 1500,"Expected RPM interpolation changed.");
        Assert(p.Observe(70,1100,0) == null,"Plausible RPM faulted.");
        Assert(p.Observe(70,100,1000) == null,"Deviation during the settle period faulted.");
        Assert(p.Observe(70,100,4500) == null && p.Observe(70,100,9000) == null && p.Observe(70,100,9600) == "rpm_implausible","Persistent deviation was not detected after settling.");
        var q = new RpmPlausibility(new[] { 50, 100 }, new[] { 800.0, 1500.0 });
        q.Observe(100,1500,0);
        Assert(q.Observe(100,1490,10000) == null && q.Observe(30,0,20000) == null,"Untested duties or small deviations faulted.");
        Reject(delegate { new RpmPlausibility(new[] { 50 }, new[] { 800.0 }); },"Single tested duty accepted.");
        Reject(delegate { new RpmPlausibility(new[] { 70, 50 }, new[] { 800.0, 900.0 }); },"Unordered tested duties accepted.");
        Reject(delegate { new RpmPlausibility(new[] { 50, 70 }, new[] { 900.0, 800.0 }); },"Falling tested RPM accepted.");
        Reject(delegate { new RpmPlausibility(new[] { 30, 70 }, new[] { 500.0, 800.0 }); },"Tested duty below 40% accepted.");
    }
    private static string Channel(string extra, int floor, string tier, string role)
    {
        return "{\"control_id\":\"/lpc/it8689e/0/control/1\",\"temperature_id\":\"/lpc/it8689e/0/temperature/0\",\"rpm_id\":\"/lpc/it8689e/0/fan/1\"," +
            "\"role\":\"" + role + "\",\"tier\":\"" + tier + "\",\"floor_percent\":" + floor + ",\"critical_c\":85," +
            "\"curve\":{\"points\":[{\"temperature_c\":30,\"duty_percent\":" + floor + "},{\"temperature_c\":70,\"duty_percent\":100}],\"minimum_percent\":" + floor + ",\"critical_c\":85,\"hysteresis_c\":2}" + extra + "}";
    }
    private const string Bands = ",\"plausibility\":[{\"duty_percent\":50,\"rpm\":800},{\"duty_percent\":70,\"rpm\":1100},{\"duty_percent\":100,\"rpm\":1500}]";
    private static string Config(params string[] channels) { return "{\"version\":1,\"channels\":[" + String.Join(",",channels) + "]}"; }
    private static void Configuration()
    {
        var parsed = BackgroundChannelConfig.ParseAll(Config(Channel(Bands,40,"lhm_supported","fan")));
        Assert(parsed.Count == 1 && parsed[0].Tier == NativeTier.LhmSupported && parsed[0].Plausibility != null,"Tested LHM channel rejected.");
        var binding = parsed[0].Binding();
        Assert((string)binding["tier"] == "lhm_supported" && (int)binding["floor_percent"] == 40 && (string)binding["role"] == "fan" && !binding.ContainsKey("pump_unlocked"),"Worker binding does not carry the channel limits.");
        var verified = BackgroundChannelConfig.ParseAll(Config(Channel("",40,"verified","fan")))[0].Binding();
        Assert(!verified.ContainsKey("tier"),"Verified background channel did not use the legacy binding.");
        BackgroundChannelConfig.ParseAll(Config(Channel("",0,"unrestricted","fan")));
        BackgroundChannelConfig.ParseAll(Config(Channel(",\"pump_unlocked\":true",20,"unrestricted","pump")));
        BackgroundChannelConfig.ParseAll(Config(Channel("",100,"lhm_supported","pump")));
        BackgroundChannelConfig.ParseAll(Config());
        foreach (string bad in new[] {
            Config(Channel("",40,"lhm_supported","fan")),                 // untested LHM reduction
            Config(Channel(Bands,0,"lhm_supported","fan")),               // fan stop without unlock
            Config(Channel("",30,"verified","fan")),
            Config(Channel("",60,"unrestricted","pump")),                 // pump without second confirmation
            Config(Channel("",60,"lhm_supported","pump")),
            Config(Channel(",\"extra\":1",40,"verified","fan")),
            Config(Channel(Bands,40,"lhm_supported","fan"),Channel(Bands,40,"lhm_supported","fan")),
            Config(Channel("",40,"verified","fan").Replace("temperature/0","temperature/0x")),
            Config(Channel("",40,"verified","fan").Replace("/lpc/it8689e/0/fan/1","/lpc/nct6701d/0/fan/1")),
            Config(Channel("",40,"verified","fan").Replace("\"critical_c\":85,\"curve\"","\"critical_c\":120,\"curve\"")),
            Config(Channel("",40,"verified","fan").Replace("\"hysteresis_c\":2","\"hysteresis_c\":2,\"x\":1")),
            "{\"version\":2,\"channels\":[]}",
            "not json" })
            Reject(delegate { BackgroundChannelConfig.ParseAll(bad); },"Unsafe background configuration accepted: " + bad);
        // CPU/GPU and mixed (hottest-of) temperature sources.
        BackgroundChannelConfig.ParseAll(Config(Channel("",40,"verified","fan").Replace("/lpc/it8689e/0/temperature/0","/amdcpu/0/temperature/2,/gpu-nvidia/0/temperature/0,/lpc/it8689e/0/temperature/0")));
        Assert(NativeSources.Temperatures("/intelcpu/0/temperature/5").Length == 1 && NativeSources.IsTemperatureList("/gpu-intel-integrated/0/temperature/0"),"CPU/GPU temperature sources rejected.");
        foreach (string bad in new[] { "", "/amdcpu/0/temperature/1,/amdcpu/0/temperature/1", "/a/0/temperature/1", "/amdcpu/0/load/1", "/amdcpu/0/temperature/1,/amdcpu/0/temperature/2,/amdcpu/0/temperature/3,/amdcpu/0/temperature/4" })
            Assert(!NativeSources.IsTemperatureList(bad),"Unsafe temperature source accepted: " + bad);
        Assert(!NativeSources.IsChannel("/amdcpu/0/fan/1") && NativeSources.IsChannel("/lpc/nct6701d/0/fan/2"),"Fan/control identities must stay SuperIO.");
        var many = new List<string>();
        for (int i = 0; i < 9; i++) many.Add(Channel("",40,"verified","fan").Replace("control/1","control/" + i));
        Reject(delegate { BackgroundChannelConfig.ParseAll(Config(many.ToArray())); },"More than eight background channels accepted.");
    }
    private static void Controller()
    {
        var config = BackgroundChannelConfig.ParseAll(Config(Channel(Bands,40,"lhm_supported","fan")))[0];
        var controller = new BackgroundChannelController(config);
        var session = new FakeBackgroundSession { State = "active", Temperature = 20, Rpm = 900, AgeMs = 100 };
        Assert(controller.Step(session,0) && session.Duties[0] == 40 && controller.State == "running","Cool channel did not run at the tier floor.");
        session.Temperature = 90;
        Assert(controller.Step(session,500) && session.Duties[1] == 100,"Critical temperature did not command 100%.");
        session.AgeMs = 5000; session.Temperature = 20;
        Assert(controller.Step(session,600) && session.Duties[2] == 100,"Stale telemetry did not command 100%.");
        // Persistent implausible RPM at 40% (expected ~below tested range: no check) vs 70%.
        session.AgeMs = 100; session.Temperature = 50; session.Rpm = 50;
        long now = 1000;
        bool running = true;
        while (running && now < 30000) { running = controller.Step(session,now); now += 500; }
        Assert(!running && controller.Fault == "rpm_implausible" && session.Closed,"LHM-supported plausibility fault did not close (return) the channel.");

        // A restarted session gets its settle time again instead of the old deviation.
        controller.Restart();
        session.Closed = false; session.Rpm = 1500; // Still spinning down from 100%.
        now += 60000;
        long restarted = now;
        running = true;
        while (running && now < restarted + 8000) { running = controller.Step(session,now); now += 500; }
        Assert(running && controller.Fault == null,"A restarted channel was latched off by the deviation of its previous session.");

        var restarts = new BackgroundRestarts();
        for (int i = 0; i < 3; i++) Assert(restarts.Failed(5000) == BackgroundRestarts.RetryMs,"Early retry was delayed.");
        Assert(restarts.Failed(5000) == BackgroundRestarts.BackoffMs,"A channel that fails right after every start never backed off.");
        Assert(restarts.Failed(BackgroundRestarts.StableMs) == BackgroundRestarts.RetryMs,"A long session did not end the failure row.");

        var request = new[] { "--request-control-authorization","/lpc/it8689e/0/control/1","/lpc/it8689e/0/temperature/0","/lpc/it8689e/0/fan/1","85","40" };
        Assert(NativeControlBroker.IsAuthorizationRequest(request),"Verified authorization request refused.");
        var tiered = new List<string>(request); tiered.Add("lhm_supported"); tiered.Add("fan");
        Assert(NativeControlBroker.IsAuthorizationRequest(tiered.ToArray()),"Tiered authorization request refused.");

        var unlocked = BackgroundChannelConfig.ParseAll(Config(Channel(Bands,0,"unrestricted","fan")))[0];
        var free = new BackgroundChannelController(unlocked);
        var stopped = new FakeBackgroundSession { State = "active", Temperature = 50, Rpm = 0, AgeMs = 100 };
        now = 0; running = true;
        while (running && now < 30000) { running = free.Step(stopped,now); now += 500; }
        Assert(running && free.Warning == "rpm_implausible" && !stopped.Closed,"Unrestricted plausibility deviation was not only a warning.");
        stopped.Temperature = 10;
        free.Step(stopped,now);
        Assert(stopped.Duties[stopped.Duties.Count-1] == 0,"Unrestricted channel could not reach 0%.");

        var ended = new FakeBackgroundSession { State = "emergency", Reason = "lease_expired" };
        Assert(!new BackgroundChannelController(config).Step(ended,0) && ended.Duties.Count == 0,"Terminal worker state was driven further.");
    }
}
