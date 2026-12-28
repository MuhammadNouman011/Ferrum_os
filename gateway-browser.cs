// The live part of Ferrum Browser's "full web" mode, compiled by gateway-browser.ps1.
//
// A headless Edge or Chrome on this PC draws the pages. It sends a new picture whenever
// a page changes (DevTools "screencast"), and Ferrum keeps one request waiting for the
// next one. Clicks, keys and scrolling are passed on at once and wait for nothing, so a
// slow page never holds up the rest.
//
//   /rb/open?tab=1&w=1600&h=900&url=...     open a page in tab 1
//   /rb/live?tab=1&since=N&wait=8000        the picture after number N, when there is one
//   /rb/click, wheel, scrollto, type, key, back, forward, reload, close
//
// /rb/live answers "same", or seven lines (number, url, title, ready state, scroll
// position, page height, view height) and the JPEG; no JPEG if only the lines changed.
using System;
using System.Collections;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Collections.Specialized;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Net.WebSockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Web.Script.Serialization;

public static class FerrumWeb
{
    const int Port = 9339;
    static HttpListener listener;
    static string exe, profile;
    static Process browser;
    static readonly object starting = new object();
    static readonly Dictionary<string, Tab> tabs = new Dictionary<string, Tab>();
    static readonly BlockingCollection<HttpListenerContext> others = new BlockingCollection<HttpListenerContext>();
    static string front = "";

    public static void Start(HttpListener l, string browserExe, string profileDir)
    {
        listener = l; exe = browserExe; profile = profileDir;
        Run(Accept);
        Run(Rest);
        // have the browser ready before the first page is asked for
        if (exe != null) Run(delegate { Thread.Sleep(4000); try { Ready(); } catch { } });
    }

    /// The next request that is not about web pages.
    public static HttpListenerContext Next() { return others.Take(); }

    static void Run(ThreadStart f) { var t = new Thread(f); t.IsBackground = true; t.Start(); }

    static void Accept()
    {
        while (listener.IsListening)
        {
            HttpListenerContext c;
            try { c = listener.GetContext(); } catch { return; }
            if (!c.Request.Url.AbsolutePath.StartsWith("/rb/")) { others.Add(c); continue; }
            Run(delegate
            {
                try
                {
                    // other web pages on this PC cannot add this header
                    if (c.Request.Headers["X-Ferrum"] != "1") Text(c, 403, "for Ferrum only");
                    else Handle(c);
                }
                catch (Exception e) { try { Text(c, 503, e.GetBaseException().Message); } catch { } }
            });
        }
    }

    // pages nobody looks at need no pictures
    static void Rest()
    {
        while (true)
        {
            Thread.Sleep(2000);
            Tab[] all; lock (tabs) { all = new List<Tab>(tabs.Values).ToArray(); }
            foreach (var t in all) t.RestIfUnseen();
        }
    }

    static void Text(HttpListenerContext c, int status, string s) { Bytes(c, status, Encoding.UTF8.GetBytes(s), null); }

    static void Bytes(HttpListenerContext c, int status, byte[] a, byte[] b)
    {
        c.Response.StatusCode = status;
        c.Response.ContentType = "application/x-ferrum-frame";
        c.Response.ContentLength64 = a.Length + (b == null ? 0 : b.Length);
        c.Response.OutputStream.Write(a, 0, a.Length);
        if (b != null) c.Response.OutputStream.Write(b, 0, b.Length);
        c.Response.OutputStream.Close();
    }

    static string Get(string verb, string path)
    {
        var r = (HttpWebRequest)WebRequest.Create("http://127.0.0.1:" + Port + path);
        r.Method = verb; r.Timeout = 3000; r.Proxy = null; r.ContentLength = 0;
        using (var a = r.GetResponse()) using (var s = new StreamReader(a.GetResponseStream())) return s.ReadToEnd();
    }

    static void Ready()
    {
        lock (starting)
        {
            if (browser != null && !browser.HasExited) return;
            if (exe == null) throw new Exception("Full web pages need Microsoft Edge or Google Chrome on this PC");
            lock (tabs) { foreach (var t in tabs.Values) t.Dispose(); tabs.Clear(); }
            front = "";
            var i = new ProcessStartInfo(exe, "--headless=new --remote-debugging-port=" + Port + " --user-data-dir=\"" + profile + "\"" +
                " --hide-scrollbars --mute-audio --no-first-run --no-default-browser-check --disable-extensions" +
                " --disable-smooth-scrolling --disable-background-timer-throttling --disable-renderer-backgrounding" +
                " --disable-backgrounding-occluded-windows --lang=en-US about:blank");
            i.UseShellExecute = false;
            browser = Process.Start(i);
            EndWithUs(browser);
            for (int n = 0; n < 150; n++)
            {
                try { Get("GET", "/json/version"); Console.WriteLine("  page renderer ready"); return; } catch { Thread.Sleep(100); }
            }
            throw new Exception("The page renderer did not start");
        }
    }

    static void Handle(HttpListenerContext c)
    {
        var q = c.Request.QueryString;
        string action = c.Request.Url.AbsolutePath.Substring(4), id = q["tab"] ?? "0";
        Tab t;
        if (action == "close")
        {
            lock (tabs) { if (tabs.TryGetValue(id, out t)) tabs.Remove(id); }
            if (t != null) { t.Dispose(); try { Get("GET", "/json/close/" + t.Target); } catch { } }
            Text(c, 200, "ok");
            return;
        }
        Ready();
        lock (tabs)
        {
            if (!tabs.TryGetValue(id, out t) || t.Closed)
            {
                var made = (Dictionary<string, object>)new JavaScriptSerializer().DeserializeObject(Get("PUT", "/json/new?about:blank"));
                t = new Tab((string)made["webSocketDebuggerUrl"], (string)made["id"]);
                tabs[id] = t;
            }
            t.Size(Int(q, "w"), Int(q, "h"));
            if (front != id) { front = id; t.Send("Page.bringToFront", null); }
        }
        if (action == "live")
        {
            byte[] head, jpg;
            if (t.Wait(Int(q, "since"), Math.Min(Int(q, "wait"), 20000), out head, out jpg)) Bytes(c, 200, head, jpg);
            else Text(c, 200, "same\n");
            return;
        }
        t.Act(action, q);
        Text(c, 200, "ok");
    }

    public static int Int(NameValueCollection q, string k) { int v; int.TryParse(q[k], out v); return v; }

    // ---- the browser ends together with the gateway, however that ends -----------------

    [DllImport("kernel32.dll")] static extern IntPtr CreateJobObject(IntPtr a, string name);
    [DllImport("kernel32.dll")] static extern bool SetInformationJobObject(IntPtr job, int kind, IntPtr info, int size);
    [DllImport("kernel32.dll")] static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
    static IntPtr job;

    static void EndWithUs(Process p)
    {
        try
        {
            if (job == IntPtr.Zero)
            {
                job = CreateJobObject(IntPtr.Zero, null);
                int size = IntPtr.Size == 8 ? 144 : 112;      // JOBOBJECT_EXTENDED_LIMIT_INFORMATION
                IntPtr m = Marshal.AllocHGlobal(size);
                for (int i = 0; i < size; i++) Marshal.WriteByte(m, i, 0);
                Marshal.WriteInt32(m, 16, 0x2000);            // LimitFlags = KILL_ON_JOB_CLOSE
                SetInformationJobObject(job, 9, m, size);
                Marshal.FreeHGlobal(m);
            }
            AssignProcessToJobObject(job, p.Handle);
        }
        catch { }
    }
}

/// One page of the headless browser.
public class Tab
{
    // links that want a new window open here: Ferrum could not show another one
    const string SameTab = "addEventListener('click',function(e){var a=e.target&&e.target.closest&&e.target.closest('a[target]');if(a)a.target='_self'},true);" +
        "window.open=function(u){if(u)location.href=u;return window};";
    const string Look = "JSON.stringify([location.href,document.title,document.readyState,Math.max(document.documentElement?document.documentElement.scrollHeight:0,document.body?document.body.scrollHeight:0),innerHeight])";
    static readonly Dictionary<string, int> Keys = new Dictionary<string, int> {
        {"Enter",13},{"Backspace",8},{"Tab",9},{"Escape",27},{"Delete",46},{"ArrowLeft",37},{"ArrowUp",38},
        {"ArrowRight",39},{"ArrowDown",40},{"Home",36},{"End",35},{"PageUp",33},{"PageDown",34} };

    public readonly string Target;
    public volatile bool Closed;
    readonly ClientWebSocket ws = new ClientWebSocket();
    readonly object sending = new object(), state = new object();
    int ids, lookId, shotId, w, h, seq, picSeq, docH, viewH, scroll;
    long lookAt, seenAt, sentAt;
    bool casting, blank = true;
    byte[] pic;
    string url = "", title = "", ready = "loading";
    static long googleRests;

    static long Now { get { return Stopwatch.GetTimestamp() * 1000 / Stopwatch.Frequency; } }

    public Tab(string address, string target)
    {
        Target = target;
        if (!ws.ConnectAsync(new Uri(address), CancellationToken.None).Wait(5000)) throw new Exception("The page renderer does not answer");
        var t = new Thread(Receive); t.IsBackground = true; t.Start();
        Send("Page.enable", null);
        Send("Page.addScriptToEvaluateOnNewDocument", P("source", SameTab));
    }

    public void Dispose()
    {
        Closed = true;
        try { ws.Abort(); } catch { }
        lock (state) Monitor.PulseAll(state);
    }

    static Dictionary<string, object> P(params object[] kv)
    {
        var d = new Dictionary<string, object>();
        for (int i = 0; i < kv.Length; i += 2) d[(string)kv[i]] = kv[i + 1];
        return d;
    }

    public int Send(string method, Dictionary<string, object> p)
    {
        lock (sending)
        {
            int id = ++ids;
            var bytes = Encoding.UTF8.GetBytes(new JavaScriptSerializer().Serialize(P("id", id, "method", method, "params", p ?? P())));
            try
            {
                if (!ws.SendAsync(new ArraySegment<byte>(bytes), WebSocketMessageType.Text, true, CancellationToken.None).Wait(5000)) Dispose();
            }
            catch { Dispose(); }
            return id;
        }
    }

    public void Size(int nw, int nh)
    {
        if (nw < 200 || nh < 150) return;
        lock (state)
        {
            seenAt = Now;
            bool same = nw == w && nh == h;
            if (same && casting) return;
            w = nw; h = nh; casting = true;
            if (!same) Send("Emulation.setDeviceMetricsOverride", P("width", w, "height", h, "deviceScaleFactor", 1, "mobile", false));
            Send("Page.startScreencast", P("format", "jpeg", "quality", 74, "maxWidth", w, "maxHeight", h, "everyNthFrame", 2));
        }
    }

    public void RestIfUnseen()
    {
        lock (state)
        {
            if (!casting || Now - seenAt < 12000) return;
            casting = false;
            Send("Page.stopScreencast", null);
        }
    }

    static string Bing(string s) { return "https://www.bing.com/search?q=" + Uri.EscapeDataString(s); }

    /// What a Google address searches for.
    static string Searched(string u)
    {
        int at = u.IndexOf("/search?");
        if (at < 0) return null;
        foreach (var kv in u.Substring(at + 8).Split('&'))
            if (kv.StartsWith("q=")) return Uri.UnescapeDataString(kv.Substring(2).Replace('+', ' '));
        return null;
    }

    void AskLook()
    {
        lock (state)
        {
            if (lookId != 0 && Now - lookAt < 700) return;
            lookAt = Now;
            lookId = Send("Runtime.evaluate", P("expression", Look, "returnByValue", true));
        }
    }

    void Changed() { seq++; Monitor.PulseAll(state); }

    void Receive()
    {
        var buf = new byte[262144];
        var js = new JavaScriptSerializer { MaxJsonLength = 64 << 20 };
        try
        {
            while (!Closed)
            {
                var ms = new MemoryStream();
                WebSocketReceiveResult r;
                do
                {
                    r = ws.ReceiveAsync(new ArraySegment<byte>(buf), CancellationToken.None).Result;
                    if (r.MessageType == WebSocketMessageType.Close) { Dispose(); return; }
                    ms.Write(buf, 0, r.Count);
                } while (!r.EndOfMessage);
                try { Message((Dictionary<string, object>)js.DeserializeObject(Encoding.UTF8.GetString(ms.GetBuffer(), 0, (int)ms.Length))); }
                catch (Exception e) { Console.WriteLine("  page renderer: " + e.Message); }
            }
        }
        catch { Dispose(); }
    }

    static object At(object o, params string[] path)
    {
        foreach (var k in path)
        {
            var d = o as Dictionary<string, object>;
            if (d == null || !d.TryGetValue(k, out o)) return null;
        }
        return o;
    }

    void Message(Dictionary<string, object> m)
    {
        if (m.ContainsKey("id"))
        {
            int id = Convert.ToInt32(m["id"]);
            if (id == lookId) Looked(At(m, "result", "result", "value") as string);
            else if (id == shotId) { var d = At(m, "result", "data") as string; if (d != null) Picture(Convert.FromBase64String(d), scroll); }
            return;
        }
        var p = At(m, "params");
        switch ((string)m["method"])
        {
            case "Page.screencastFrame":
                Send("Page.screencastFrameAck", P("sessionId", At(p, "sessionId")));
                Picture(Convert.FromBase64String((string)At(p, "data")), Convert.ToInt32(At(p, "metadata", "scrollOffsetY") ?? 0));
                AskLook();
                break;
            case "Page.frameNavigated":
                if (At(p, "frame", "parentId") != null) break;
                lock (state)
                {
                    var u = (string)At(p, "frame", "url");
                    if (u == "about:blank") break;
                    blank = false; url = u; ready = "loading"; Changed();
                }
                // Google sometimes wants proof that no robot is asking. This is an automated
                // browser, so leave Google alone for a while and search with Bing.
                if (url.StartsWith("https://www.google.com/sorry/"))
                {
                    googleRests = Now + 30 * 60 * 1000;
                    var s = Searched(Uri.UnescapeDataString(url));
                    if (s != null)
                    {
                        Console.WriteLine("  Google asks for a check: searching with Bing instead");
                        Send("Page.navigate", P("url", Bing(s)));
                    }
                }
                AskLook();
                break;
            case "Page.domContentEventFired":
            case "Page.loadEventFired":
                lock (state) lookId = 0;
                AskLook();
                break;
            case "Page.javascriptDialogOpening":
                // a message box would stop the page for good
                Send("Page.handleJavaScriptDialog", P("accept", (string)At(p, "type") != "confirm"));
                break;
        }
    }

    void Picture(byte[] jpg, int y) { lock (state) { pic = jpg; scroll = y; Changed(); picSeq = seq; } }

    void Looked(string json)
    {
        lock (state)
        {
            lookId = 0;
            if (json == null) return;
            var a = (IList)new JavaScriptSerializer().DeserializeObject(json);
            if ((string)a[0] == "about:blank") return;
            int dh = Convert.ToInt32(a[3]), vh = Convert.ToInt32(a[4]);
            string t = ((string)a[1]).Replace('\n', ' ').Replace('\r', ' ');
            if (url == (string)a[0] && title == t && ready == (string)a[2] && docH == dh && viewH == vh) return;
            url = (string)a[0]; title = t; ready = (string)a[2]; docH = dh; viewH = vh;
            Changed();
        }
    }

    /// Waits for something newer than `since`.
    public bool Wait(int since, int ms, out byte[] head, out byte[] jpg)
    {
        head = jpg = null;
        long end = Now + ms, shot = Now + 2500;
        lock (state)
        {
            seenAt = Now;
            if (since > seq) since = 0;     // the renderer was started again
            while (seq <= since || pic == null || (blank && Now < end - ms + 6000))
            {
                if (Closed) throw new Exception("The page was closed");
                long left = end - Now;
                if (left <= 0) return false;
                if (pic == null && !blank && Now > shot)
                {
                    shot = Now + 4000;
                    shotId = Send("Page.captureScreenshot", P("format", "jpeg", "quality", 74));
                }
                Monitor.Wait(state, (int)Math.Min(left, 500));
            }
            // about 25 pictures a second are plenty for the emulated network card
            long gap = sentAt + 40 - Now;
            if (gap > 0) Monitor.Wait(state, (int)gap);
            sentAt = seenAt = Now;
            head = Encoding.UTF8.GetBytes(seq + "\n" + url + "\n" + title + "\n" + ready + "\n" + scroll + "\n" + docH + "\n" + viewH + "\n");
            if (picSeq > since) jpg = pic;
            return true;
        }
    }

    void Mouse(string type, int x, int y, bool button)
    {
        var p = P("type", type, "x", x, "y", y);
        if (button) { p["button"] = "left"; p["clickCount"] = 1; }
        Send("Input.dispatchMouseEvent", p);
    }

    void Evaluate(string js) { Send("Runtime.evaluate", P("expression", js)); }

    public void Act(string action, NameValueCollection q)
    {
        int x = FerrumWeb.Int(q, "x"), y = FerrumWeb.Int(q, "y");
        switch (action)
        {
            case "open":
                var u = q["url"] ?? "about:blank";
                if (u.StartsWith("https://www.google.com/search?") && Now < googleRests) u = Bing(Searched(u) ?? "");
                lock (state) { url = u; ready = "loading"; Changed(); }
                Send("Page.navigate", P("url", u));
                break;
            case "click":
                Mouse("mouseMoved", x, y, false); Mouse("mousePressed", x, y, true); Mouse("mouseReleased", x, y, true);
                break;
            case "move": Mouse("mouseMoved", x, y, false); break;
            case "wheel":
                Send("Input.dispatchMouseEvent", P("type", "mouseWheel", "x", x, "y", y, "deltaX", 0, "deltaY", FerrumWeb.Int(q, "dy")));
                break;
            case "scrollto": Evaluate("scrollTo(0," + y + ")"); break;
            case "type":
                foreach (char ch in q["t"] ?? "")
                {
                    Send("Input.dispatchKeyEvent", P("type", "keyDown", "text", ch.ToString(), "key", ch.ToString()));
                    Send("Input.dispatchKeyEvent", P("type", "keyUp", "key", ch.ToString()));
                }
                break;
            case "key":
                int vk; string k = q["k"] ?? "";
                if (!Keys.TryGetValue(k, out vk)) break;
                Send("Input.dispatchKeyEvent", P("type", "rawKeyDown", "key", k, "code", k, "windowsVirtualKeyCode", vk));
                if (k == "Enter") Send("Input.dispatchKeyEvent", P("type", "char", "text", "\r", "key", k, "windowsVirtualKeyCode", vk));
                Send("Input.dispatchKeyEvent", P("type", "keyUp", "key", k, "code", k, "windowsVirtualKeyCode", vk));
                break;
            case "back": Evaluate("history.back()"); break;
            case "forward": Evaluate("history.forward()"); break;
            case "reload": Send("Page.reload", null); break;
        }
    }
}
