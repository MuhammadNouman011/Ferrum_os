//! Everyday apps: Clock (calendar, stopwatch, timer) and Weather.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use crate::apps_games::button;
use crate::apps_net::{start_job, Field, Shared};
use crate::canvas::Canvas;
use crate::desktop;
use crate::font::{self, Weight};
use crate::gfx::Color;
use crate::interrupts::ticks;
use crate::keyboard::Key;
use crate::net::{self, Url};
use crate::time;
use crate::ui::{self, Icon};

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
    "December",
];
const INK: Color = Color::hex(0x14161c);

// ======================================================================================
// Clock
// ======================================================================================

/// When the running timer ends (0 = no timer). It lives outside the window, so
/// closing the Clock does not stop it; the desktop rings it.
static TIMER_END: AtomicU64 = AtomicU64::new(0);

/// Called by the desktop on every pass: true once, when the timer runs out.
pub fn timer_rang() -> bool {
    let end = TIMER_END.load(Ordering::Relaxed);
    if end != 0 && ticks() >= end {
        TIMER_END.store(0, Ordering::Relaxed);
        return true;
    }
    false
}

const PAGES: [&str; 3] = ["Clock", "Stopwatch", "Timer"];
/// timer lengths offered, in minutes
const PRESETS: [u64; 6] = [1, 3, 5, 10, 25, 60];

pub struct Clock {
    page: usize,
    /// the calendar shows this month
    year: u16,
    month: u8,
    /// stopwatch: time collected before the last start, and that start
    kept: u64,
    since: Option<u64>,
    laps: Vec<u64>,
    /// timer: full length, and what is left while paused
    length: u64,
    paused: Option<u64>,
    w: isize,
}

fn days_in(y: u16, m: u8) -> u8 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

impl Clock {
    pub fn new() -> Self {
        let (year, month, _) = time::rtc_date();
        let running = TIMER_END.load(Ordering::Relaxed);
        let left = running.saturating_sub(ticks());
        Clock {
            page: if running != 0 { 2 } else { 0 },
            year,
            month,
            kept: 0,
            since: None,
            laps: Vec::new(),
            length: left.max(5 * 60_000),
            paused: None,
            w: 760,
        }
    }

    pub fn is_busy(&self) -> bool {
        (self.page == 1 && self.since.is_some()) || (self.page == 2 && TIMER_END.load(Ordering::Relaxed) != 0)
    }

    fn elapsed(&self) -> u64 {
        self.kept + self.since.map_or(0, |t| ticks() - t)
    }

    fn turn_month(&mut self, by: i32) {
        let m = self.year as i32 * 12 + self.month as i32 - 1 + by;
        self.year = (m / 12).clamp(1970, 2199) as u16;
        self.month = (m % 12 + 1) as u8;
    }

    /// Two buttons under the stopwatch and the timer.
    fn action(&self, i: usize) -> (isize, isize, usize, usize) {
        (self.w / 2 - 170 + i as isize * 180, 396, 160, 44)
    }

    fn preset(&self, i: usize) -> (isize, isize, usize, usize) {
        (self.w / 2 - 6 * 46 + i as isize * 93, 84, 84, 36)
    }

    fn toggle(&mut self) {
        let now = ticks();
        if self.page == 1 {
            match self.since.take() {
                Some(t) => self.kept += now - t,
                None => self.since = Some(now),
            }
        } else if self.page == 2 {
            let end = TIMER_END.load(Ordering::Relaxed);
            if end != 0 {
                self.paused = Some(end.saturating_sub(now).max(1));
                TIMER_END.store(0, Ordering::Relaxed);
            } else {
                let left = self.paused.take().unwrap_or(self.length);
                TIMER_END.store(now + left, Ordering::Relaxed);
            }
        }
    }

    fn second(&mut self) {
        if self.page == 1 {
            if self.since.is_some() {
                self.laps.insert(0, self.elapsed());
                self.laps.truncate(20);
            } else {
                self.kept = 0;
                self.laps.clear();
            }
        } else if self.page == 2 {
            TIMER_END.store(0, Ordering::Relaxed);
            self.paused = None;
        }
    }

    pub fn on_key(&mut self, key: Key) {
        match key {
            Key::Tab => self.page = (self.page + 1) % PAGES.len(),
            Key::Char(' ') | Key::Enter => self.toggle(),
            Key::Left if self.page == 0 => self.turn_month(-1),
            Key::Right if self.page == 0 => self.turn_month(1),
            _ => {}
        }
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        for i in 0..PAGES.len() {
            let (px, pw) = self.page_tab(i);
            if ui::inside(x, y, px, 16, pw, 38) {
                self.page = i;
                return;
            }
        }
        if self.page == 0 {
            let cx = self.calendar_x();
            if ui::inside(x, y, cx + 280, 84, 34, 34) {
                self.turn_month(-1);
            } else if ui::inside(x, y, cx + 318, 84, 34, 34) {
                self.turn_month(1);
            }
            return;
        }
        for i in 0..2 {
            let (bx, by, bw, bh) = self.action(i);
            if ui::inside(x, y, bx, by, bw, bh) {
                if i == 0 { self.toggle() } else { self.second() }
                return;
            }
        }
        if self.page == 2 {
            for (i, m) in PRESETS.iter().enumerate() {
                let (bx, by, bw, bh) = self.preset(i);
                if ui::inside(x, y, bx, by, bw, bh) {
                    self.length = m * 60_000;
                    self.paused = None;
                    TIMER_END.store(0, Ordering::Relaxed);
                }
            }
        }
    }

    fn page_tab(&self, i: usize) -> (isize, usize) {
        (self.w / 2 - 180 + i as isize * 120, 118)
    }

    fn calendar_x(&self) -> isize {
        self.w - 32 - 352
    }

    pub fn render(&mut self, c: &mut Canvas) {
        self.w = c.w as isize;
        c.fill(ui::WIN_BG);
        // one segmented switch for the three pages
        let (x0, _) = self.page_tab(0);
        c.rrect(x0 - 4, 12, 366, 46, 4, Color::hex(0x2a2d34), 255);
        for (i, name) in PAGES.iter().enumerate() {
            let (x, w) = self.page_tab(i);
            let on = self.page == i;
            let hot = ui::hovered(x, 16, w, 38);
            if on {
                c.rrect(x, 16, w, 38, 4, ui::accent(), 255);
            } else if hot {
                c.rrect(x, 16, w, 38, 4, ui::WHITE, 18);
            }
            font::centered(c, x, w, 25, name, 15, Weight::Semibold, if on { INK } else { ui::TEXT });
        }
        match self.page {
            0 => self.draw_clock(c),
            1 => self.draw_stopwatch(c),
            _ => self.draw_timer(c),
        }
    }

    fn draw_clock(&self, c: &mut Canvas) {
        let (hh, mm, ss) = time::rtc_time();
        let (cx, cy, r) = (186isize, 226isize, 136isize);
        c.shadow(cx - r, cy - r + 4, 2 * r as usize, 2 * r as usize, r as usize, 14, 110);
        c.disc(cx, cy, r, Color::hex(0xf4f1ec), 255);
        c.disc(cx, cy, r - 5, Color::hex(0xfffdf9), 255);
        // positions on the dial in 1/16 pixel; `turn` goes from 0 to 1 clockwise
        let at = |turn: f32, rad: f32| {
            let a = turn * 2.0 * core::f32::consts::PI;
            (cx * 16 + 8 + (ui::sin(a) * rad * 16.0) as isize, cy * 16 + 8 - (ui::cos(a) * rad * 16.0) as isize)
        };
        for k in 0..60 {
            let hour = k % 5 == 0;
            let t = k as f32 / 60.0;
            let (a, b) = (at(t, 122.0), at(t, if hour { 110.0 } else { 119.0 }));
            let (w, col) = if hour { (48, 0x3b3f4a) } else { (24, 0xb9b5ae) };
            ui::capsule16(c, a.0, a.1, b.0, b.1, w, Color::hex(col), 255);
        }
        let s = ss as f32 / 60.0;
        let m = (mm as f32 + s) / 60.0;
        let h = ((hh % 12) as f32 + m) / 12.0;
        let mut hand = |turn: f32, len: f32, back: f32, w: isize, col: Color| {
            let (a, b) = (at(turn, -back), at(turn, len));
            ui::capsule16(c, a.0, a.1, b.0, b.1, w * 16, col, 255);
        };
        hand(h, 68.0, 0.0, 8, Color::hex(0x23262e));
        hand(m, 100.0, 0.0, 6, Color::hex(0x23262e));
        hand(s, 108.0, 20.0, 2, Color::hex(0xe4572e));
        c.disc(cx, cy, 6, Color::hex(0xe4572e), 255);
        let t = crate::prefs::time_text(hh, mm, Some(ss));
        font::centered(c, cx - 150, 300, 376, &t, 34, Weight::Light, ui::WHITE);
        font::centered(c, cx - 150, 300, 424, &desktop::date_text(true), 15, Weight::Regular, ui::MUTED);

        // the month
        let x = self.calendar_x();
        font::draw(c, x + 8, 88, &format!("{} {}", MONTHS[self.month as usize - 1], self.year), 19, Weight::Semibold, ui::WHITE);
        for (i, dir) in [1isize, -1].into_iter().enumerate() {
            let bx = x + 280 + i as isize * 38;
            if ui::hovered(bx, 84, 34, 34) {
                c.rrect(bx, 84, 34, 34, 4, ui::WHITE, 26);
            }
            let (mx, my) = (bx + 17, 101);
            ui::line(c, mx - 3 * dir, my, mx + 3 * dir, my - 6, 2, ui::TEXT);
            ui::line(c, mx - 3 * dir, my, mx + 3 * dir, my + 6, 2, ui::TEXT);
        }
        let today = time::rtc_date();
        // weeks start on Monday
        let first = (time::weekday(self.year, self.month, 1) + 6) % 7;
        for k in 0..7usize {
            font::centered(c, x + k as isize * 50, 50, 134, DAYS[(k + 1) % 7], 13, Weight::Regular, ui::MUTED);
        }
        for d in 1..=days_in(self.year, self.month) {
            let k = first + d as usize - 1;
            let (dx, dy) = (x + (k % 7) as isize * 50, 164 + (k / 7) as isize * 46);
            let now = today == (self.year, self.month, d);
            if now {
                c.disc(dx + 25, dy + 18, 19, ui::accent(), 255);
            }
            let col = if now {
                INK
            } else if k % 7 == 6 {
                Color::hex(0xff9b8a)
            } else {
                ui::TEXT
            };
            let weight = if now { Weight::Semibold } else { Weight::Regular };
            font::centered(c, dx, 50, dy + 7, &format!("{d}"), 16, weight, col);
        }
    }

    fn draw_actions(&self, c: &mut Canvas, first: &str, second: &str) {
        let (x, y, w, h) = self.action(0);
        button(c, x, y, w, h, first, ui::accent(), INK);
        let (x, y, w, h) = self.action(1);
        button(c, x, y, w, h, second, Color::hex(0x363a43), ui::WHITE);
    }

    fn draw_stopwatch(&self, c: &mut Canvas) {
        let t = self.elapsed();
        let text = format!("{:02}:{:02}.{:02}", t / 60_000, t / 1000 % 60, t / 10 % 100);
        font::centered(c, 0, c.w, if self.laps.is_empty() { 170 } else { 82 }, &text, 92, Weight::Light, ui::WHITE);
        for (i, lap) in self.laps.iter().take(6).enumerate() {
            let y = 206 + i as isize * 29;
            let split = lap - self.laps.get(i + 1).copied().unwrap_or(0);
            let show = |t: u64| format!("{:02}:{:02}.{:02}", t / 60_000, t / 1000 % 60, t / 10 % 100);
            let x = self.w / 2 - 170;
            font::draw(c, x, y, &format!("Lap {}", self.laps.len() - i), 15, Weight::Regular, ui::MUTED);
            font::draw(c, x + 130, y, &show(split), 15, Weight::Semibold, ui::TEXT);
            font::draw(c, x + 266, y, &show(*lap), 15, Weight::Regular, ui::MUTED);
        }
        let running = self.since.is_some();
        self.draw_actions(c, if running { "Pause" } else if t > 0 { "Continue" } else { "Start" }, if running { "Lap" } else { "Reset" });
    }

    fn draw_timer(&self, c: &mut Canvas) {
        for (i, m) in PRESETS.iter().enumerate() {
            let (x, y, w, h) = self.preset(i);
            let on = self.length == m * 60_000;
            let (bg, fg) = if on { (ui::WHITE, INK) } else { (Color::hex(0x2f333b), ui::TEXT) };
            button(c, x, y, w, h, &format!("{m} min"), bg, fg);
        }
        let end = TIMER_END.load(Ordering::Relaxed);
        let left = if end != 0 { end.saturating_sub(ticks()) } else { self.paused.unwrap_or(self.length) };
        let pct = (left * 100).div_ceil(self.length.max(1)) as usize;
        let (cx, cy) = (self.w / 2, 260);
        ui::ring(c, cx, cy, 116, 10, pct, ui::accent(), Color::hex(0x2f333b));
        let s = left.div_ceil(1000);
        let text = if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) };
        font::centered(c, cx - 110, 220, cy - 38, &text, 50, Weight::Light, ui::WHITE);
        let label = if end != 0 { "Pause" } else if self.paused.is_some() { "Continue" } else { "Start" };
        self.draw_actions(c, label, "Reset");
    }
}

// ======================================================================================
// Weather
// ======================================================================================

struct Day {
    name: &'static str,
    code: u32,
    high: i32,
    low: i32,
}

struct Report {
    place: String,
    temp: i32,
    feels: i32,
    humidity: i32,
    wind: i32,
    code: u32,
    day: bool,
    days: Vec<Day>,
}

/// Cities one click away: name, latitude, longitude.
const CITIES: [(&str, &str, &str); 6] = [
    ("Islamabad", "33.72", "73.04"),
    ("Lahore", "31.56", "74.35"),
    ("Karachi", "24.86", "67.01"),
    ("Dubai", "25.07", "55.17"),
    ("London", "51.51", "-0.13"),
    ("New York", "40.71", "-74.01"),
];

pub struct Weather {
    search: Field,
    report: Option<Report>,
    error: Option<String>,
    job: Option<Shared<Result<Report, String>>>,
    /// what to load again after an error
    wanted: Place,
    w: isize,
}

#[derive(Clone)]
enum Place {
    City(usize),
    Named(String),
}

/// The text right after `"key":` in a piece of JSON.
fn after<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let at = json.find(&format!("\"{key}\":"))? + key.len() + 3;
    Some(&json[at..])
}

fn number(json: &str, key: &str) -> Option<f32> {
    let v = after(json, key)?;
    v[..v.find([',', '}', ']'])?].trim().parse().ok()
}

fn list<'a>(json: &'a str, key: &str) -> Vec<&'a str> {
    let Some(v) = after(json, key).and_then(|v| v.strip_prefix('[')) else { return Vec::new() };
    v[..v.find(']').unwrap_or(0)].split(',').map(|s| s.trim().trim_matches('"')).collect()
}

fn text(json: &str, key: &str) -> Option<String> {
    let v = after(json, key)?.strip_prefix('"')?;
    Some(v[..v.find('"')?].chars().map(crate::html::ascii_fold).collect())
}

fn round(v: f32) -> i32 {
    (if v < 0.0 { v - 0.5 } else { v + 0.5 }) as i32
}

fn download(url: &str) -> Result<String, String> {
    let url = Url::parse(url).ok_or("The address of the weather service is wrong")?;
    let r = net::http_get(&url, &|_| {}).map_err(|e| String::from(e.text()))?;
    if r.status != 200 {
        return Err(format!("The weather service answered with error {}", r.status));
    }
    Ok(String::from_utf8_lossy(&r.body).into_owned())
}

fn look_up(place: Place) -> Result<Report, String> {
    let (name, lat, lon) = match place {
        Place::City(i) => (String::from(CITIES[i].0), String::from(CITIES[i].1), String::from(CITIES[i].2)),
        Place::Named(q) => {
            let j = download(&format!("http://geocoding-api.open-meteo.com/v1/search?count=1&name={}", net::url_encode(&q)))?;
            let missing = || format!("No city called \"{q}\" was found. Check the spelling and search again.");
            let lat = number(&j, "latitude").ok_or_else(missing)?;
            let lon = number(&j, "longitude").ok_or_else(missing)?;
            let mut name = text(&j, "name").unwrap_or(q.clone());
            if let Some(country) = text(&j, "country") {
                name = format!("{name}, {country}");
            }
            (name, format!("{lat:.2}"), format!("{lon:.2}"))
        }
    };
    let j = download(&format!(
        "http://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}\
         &current=temperature_2m,relative_humidity_2m,apparent_temperature,is_day,weather_code,wind_speed_10m\
         &daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto"
    ))?;
    let bad = || String::from("The weather service sent an answer that could not be read");
    let now = after(&j, "current").ok_or_else(bad)?;
    let daily = after(&j, "daily").ok_or_else(bad)?;
    let get = |k: &str| number(now, k).map(round).ok_or_else(bad);
    let (codes, highs, lows) = (list(daily, "weather_code"), list(daily, "temperature_2m_max"), list(daily, "temperature_2m_min"));
    let mut days = Vec::new();
    for (i, date) in list(daily, "time").iter().enumerate() {
        let mut p = date.split('-').map(|v| v.parse::<u16>().unwrap_or(1));
        let (y, m, d) = (p.next().unwrap_or(2000), p.next().unwrap_or(1), p.next().unwrap_or(1));
        let val = |l: &[&str]| l.get(i).and_then(|v| v.parse::<f32>().ok()).map(round).unwrap_or(0);
        days.push(Day {
            name: if i == 0 { "Today" } else { DAYS[time::weekday(y, (m as u8).clamp(1, 12), d as u8)] },
            code: val(&codes) as u32,
            high: val(&highs),
            low: val(&lows),
        });
    }
    Ok(Report {
        place: name,
        temp: get("temperature_2m")?,
        feels: get("apparent_temperature")?,
        humidity: get("relative_humidity_2m")?,
        wind: get("wind_speed_10m")?,
        code: get("weather_code")? as u32,
        day: get("is_day")? != 0,
        days,
    })
}

/// What the desktop widget shows: place, temperature, words, picture, high, low.
pub struct DeskWeather {
    pub place: String,
    pub temp: i32,
    pub words: &'static str,
    pub icon: Icon,
    pub high: i32,
    pub low: i32,
}

pub static DESK_WEATHER: spin::Mutex<Option<DeskWeather>> = spin::Mutex::new(None);

/// A kernel task: fetches the weather for the first city every 30 minutes.
pub fn weather_daemon() {
    loop {
        match look_up(Place::City(0)) {
            Ok(r) => {
                let (words, icon, _, _) = sky(r.code, r.day);
                let (high, low) = r.days.first().map_or((r.temp, r.temp), |d| (d.high, d.low));
                *DESK_WEATHER.lock() = Some(DeskWeather { place: r.place, temp: r.temp, words, icon, high, low });
                crate::task::sleep_ms(30 * 60 * 1000);
            }
            // no answer: try again in a minute
            Err(_) => crate::task::sleep_ms(60 * 1000),
        }
    }
}

/// WMO weather code: words, picture, and sky colours (top, bottom).
fn sky(code: u32, day: bool) -> (&'static str, Icon, u32, u32) {
    let clear = if day { (0x2a7de1, 0x86c5f7) } else { (0x0d1538, 0x39437f) };
    let grey = if day { (0x4a6a92, 0x93aec8) } else { (0x161d33, 0x3d4a6b) };
    let wet = if day { (0x34507a, 0x6f8fb3) } else { (0x111a30, 0x31456a) };
    let (words, icon, c) = match code {
        0 => ("Clear sky", if day { Icon::Sun } else { Icon::Moon }, clear),
        1 => ("Mostly clear", if day { Icon::Sun } else { Icon::Moon }, clear),
        2 => ("Partly cloudy", if day { Icon::PartlyCloudy } else { Icon::Cloud }, clear),
        3 => ("Cloudy", Icon::Cloud, grey),
        45 | 48 => ("Fog", Icon::Fog, grey),
        51..=57 => ("Drizzle", Icon::Rain, wet),
        61..=67 => ("Rain", Icon::Rain, wet),
        71..=77 | 85 | 86 => ("Snow", Icon::Snow, grey),
        80..=82 => ("Showers", Icon::Rain, wet),
        95..=99 => ("Thunderstorm", Icon::Storm, wet),
        _ => ("Mixed weather", Icon::Cloud, grey),
    };
    (words, icon, c.0, c.1)
}

impl Weather {
    pub fn new() -> Self {
        let mut w = Weather { search: Field::default(), report: None, error: None, job: None, wanted: Place::City(0), w: 820 };
        w.load(Place::City(0));
        w
    }

    pub fn is_busy(&self) -> bool {
        self.job.is_some()
    }

    fn load(&mut self, place: Place) {
        self.wanted = place.clone();
        self.error = None;
        self.job = Some(start_job("weather", move |_| look_up(place)));
    }

    pub fn on_key(&mut self, key: Key) {
        // typing anywhere searches
        if !self.search.focused {
            if !matches!(key, Key::Char(_)) {
                return;
            }
            self.search.focused = true;
        }
        if self.search.key(key) {
            let q = String::from(self.search.text.trim());
            if !q.is_empty() {
                self.search = Field::default();
                self.load(Place::Named(q));
            }
        }
    }

    fn city_chip(&self, i: usize) -> (isize, isize, usize, usize) {
        (292 + i as isize * 84, 24, 78, 36)
    }

    fn retry_button(&self) -> (isize, isize, usize, usize) {
        (self.w / 2 - 80, 320, 160, 44)
    }

    pub fn on_click(&mut self, x: isize, y: isize) {
        self.search.focused = ui::inside(x, y, 24, 22, 250, 40);
        for i in 0..CITIES.len() {
            let (bx, by, bw, bh) = self.city_chip(i);
            if ui::inside(x, y, bx, by, bw, bh) {
                self.load(Place::City(i));
                return;
            }
        }
        let (bx, by, bw, bh) = self.retry_button();
        if self.error.is_some() && ui::inside(x, y, bx, by, bw, bh) {
            self.load(self.wanted.clone());
        }
    }

    pub fn render(&mut self, c: &mut Canvas) {
        self.w = c.w as isize;
        let done = self.job.as_ref().and_then(|j| j.lock().result.take());
        if let Some(r) = done {
            self.job = None;
            match r {
                Ok(r) => self.report = Some(r),
                Err(e) => self.error = Some(e),
            }
        }
        let (_, _, top, bottom) = self.report.as_ref().map_or(("", Icon::Sun, 0x2a4a7d, 0x6d93c4), |r| sky(r.code, r.day));
        c.vline_gradient(0, 0, c.w, c.h, Color::hex(top), Color::hex(bottom));

        self.search.draw(c, 24, 22, 250, 40, "Search for a city", None);
        for (i, (name, ..)) in CITIES.iter().enumerate() {
            let (x, y, w, h) = self.city_chip(i);
            let here = self.report.as_ref().is_some_and(|r| r.place == *name);
            c.rrect(x, y, w, h, 4, ui::WHITE, if here { 70 } else if ui::hovered(x, y, w, h) { 46 } else { 22 });
            font::centered(c, x, w, y + 9, name, 13, if here { Weight::Semibold } else { Weight::Regular }, ui::WHITE);
        }

        if let Some(e) = &self.error {
            font::centered(c, 0, c.w, 190, "The weather did not load", 26, Weight::Semibold, ui::WHITE);
            for (i, l) in font::wrap(e, 16, Weight::Regular, 520).iter().take(3).enumerate() {
                font::centered(c, 0, c.w, 236 + i as isize * 24, l, 16, Weight::Regular, ui::WHITE);
            }
            let (x, y, w, h) = self.retry_button();
            button(c, x, y, w, h, "Try again", ui::WHITE, INK);
            return;
        }
        let Some(r) = &self.report else {
            font::centered(c, 0, c.w, c.h as isize / 2 - 14, "Getting the weather...", 20, Weight::Regular, ui::WHITE);
            return;
        };
        let soft = Color::hex(0xe3edf8);
        let (words, icon, ..) = sky(r.code, r.day);
        font::draw(c, 40, 92, &r.place, 24, Weight::Semibold, ui::WHITE);
        let temp = format!("{}°", r.temp);
        font::draw(c, 36, 122, &temp, 120, Weight::Light, ui::WHITE);
        font::draw(c, 42, 276, words, 22, Weight::Regular, ui::WHITE);
        if self.job.is_some() {
            font::draw(c, 42, 308, "Updating...", 14, Weight::Regular, soft);
        }
        ui::icon(c, self.w / 2 - 56, 146, 96, icon);

        let x = self.w - 290;
        let rows = [("Feels like", format!("{}°", r.feels)), ("Humidity", format!("{}%", r.humidity)), ("Wind", format!("{} km/h", r.wind))];
        for (i, (label, value)) in rows.iter().enumerate() {
            let y = 130 + i as isize * 52;
            font::draw(c, x, y + 4, label, 16, Weight::Regular, soft);
            let vw = font::width(value, 22, Weight::Semibold) as isize;
            font::draw(c, x + 250 - vw, y, value, 22, Weight::Semibold, ui::WHITE);
            if i < 2 {
                c.blend_rect(x, y + 39, 250, 1, ui::WHITE, 50);
            }
        }

        // the week, on one shared panel
        let (px, py) = (24isize, c.h as isize - 218);
        let pw = c.w - 48;
        c.rrect(px, py, pw, 170, 4, Color::rgb(0, 0, 0), 60);
        let n = r.days.len().clamp(1, 7);
        let cw = pw / n;
        for (i, d) in r.days.iter().take(7).enumerate() {
            let x = px + (i * cw) as isize;
            let (_, icon, ..) = sky(d.code, true);
            let weight = if i == 0 { Weight::Semibold } else { Weight::Regular };
            font::centered(c, x, cw, py + 16, d.name, 15, weight, ui::WHITE);
            ui::icon(c, x + (cw as isize - 48) / 2, py + 46, 48, icon);
            font::centered(c, x, cw, py + 104, &format!("{}°", d.high), 18, Weight::Semibold, ui::WHITE);
            font::centered(c, x, cw, py + 132, &format!("{}°", d.low), 15, Weight::Regular, soft);
        }
        font::centered(c, 0, c.w, c.h as isize - 34, "Weather data by Open-Meteo.com", 12, Weight::Regular, soft);
    }
}
