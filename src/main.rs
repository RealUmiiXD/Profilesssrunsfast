#![windows_subsystem = "windows"]
use macroquad::audio::*;
use macroquad::miniquad::{BlendFactor, BlendState, BlendValue, Equation};
use macroquad::prelude::*;
use macroquad::rand;
use serde_json::Value;
use std::{cell::RefCell, collections::HashMap, future::Future, pin::Pin, rc::Rc, task::*};

include!(concat!(env!("OUT_DIR"), "/assets.rs"));
const PROJECT: &str = include_str!("../project.json");
/// PNG pixels per SVG unit. Change this if your converter exported at 2x, etc.
const SVG_PNG_SCALE: f32 = 1.0;

struct Costume { name: String, center: Vec2, res: f32, img: Image, tex: Texture2D }
#[derive(Clone)]
struct Inst {
    id: u32, sprite: usize, clone: bool, alive: bool, x: f32, y: f32, dir: f32, size: f32,
    costume: usize, visible: bool, left_right: bool, ghost: f32, bright: f32, color: f32, whirl: f32,
    idx: usize, say: Option<(String, u32)>,
}
#[derive(Default)]
struct Vars { gravity: f32, speed: f32, d: i32, w: i32, a: i32, music: f32, score: usize, go: i32, started: bool, music_vol: f32, sfx_vol: f32 }
struct World {
    names: Vec<String>, costumes: Vec<Vec<Costume>>, insts: Vec<Inst>, order: Vec<u32>, next_id: u32,
    v: Vars, frame: u32, debug: bool,
    casts: Vec<&'static str>, clones: Vec<u32>, stops: bool,
    sounds: HashMap<String, (Option<Sound>, f32)>, stop_gen: u32,
}

fn rnd(a: i32, b: i32) -> i32 { (a + (rand::gen_range(0.0f32, 1.0) * (b - a + 1) as f32) as i32).min(b) }
fn wrap(d: f32) -> f32 { let r = (d + 180.0).rem_euclid(360.0) - 180.0; if r == -180.0 { 180.0 } else { r } }
fn mouse() -> Vec2 { let (x, y) = mouse_position(); vec2(x / screen_width() * 480.0 - 240.0, 180.0 - y / screen_height() * 360.0) }
fn key(k: KeyCode) -> bool { is_key_down(k) }

impl World {
    fn at(&mut self, id: u32) -> &mut Inst { self.insts.iter_mut().find(|i| i.id == id).unwrap() }
    fn get(&self, id: u32) -> &Inst { self.insts.iter().find(|i| i.id == id).unwrap() }
    fn sid(&self, name: &str) -> usize { self.names.iter().position(|n| n == name).unwrap() }
    fn original(&self, name: &str) -> u32 { let s = self.sid(name); self.insts.iter().find(|i| i.sprite == s && !i.clone).unwrap().id }
    fn cos(&self, i: &Inst) -> &Costume { &self.costumes[i.sprite][i.costume] }
    fn set_costume(&mut self, id: u32, name: &str) {
        let s = self.get(id).sprite;
        if let Some(n) = self.costumes[s].iter().position(|c| c.name == name) { self.at(id).costume = n; }
    }
    /// 1-based costume number, wrapping like Scratch.
    fn costume_num(&mut self, id: u32, n: i32) {
        let len = self.costumes[self.get(id).sprite].len() as i32;
        self.at(id).costume = (n - 1).rem_euclid(len) as usize;
    }
    fn name_of(&self, id: u32) -> String { self.cos(self.get(id)).name.clone() }
    /// Costume pixel -> stage coordinates.
    fn to_stage(&self, i: &Inst, p: Vec2) -> Vec2 {
        let c = self.cos(i);
        let mut q = (p - c.center) / c.res * (i.size / 100.0);
        let mut a = 0.0;
        if i.left_right { if i.dir < 0.0 { q.x = -q.x; } } else { a = (i.dir - 90.0).to_radians(); }
        let (s, co) = a.sin_cos();
        vec2(i.x + q.x * co - q.y * s, i.y - (q.x * s + q.y * co))
    }
    fn opaque(&self, i: &Inst, p: Vec2) -> bool {
        let c = self.cos(i);
        let mut q = vec2(p.x - i.x, i.y - p.y);
        if i.left_right { if i.dir < 0.0 { q.x = -q.x; } } else {
            let (s, co) = (-(i.dir - 90.0).to_radians()).sin_cos();
            q = vec2(q.x * co - q.y * s, q.x * s + q.y * co);
        }
        let t = q / (i.size / 100.0).max(0.001) * c.res + c.center;
        t.x >= 0.0 && t.y >= 0.0 && t.x < c.img.width as f32 && t.y < c.img.height as f32
            && c.img.bytes[(t.y as usize * c.img.width as usize + t.x as usize) * 4 + 3] > 20
    }
    fn bounds(&self, i: &Inst) -> (Vec2, Vec2) {
        let c = self.cos(i);
        let (w, h) = (c.img.width as f32, c.img.height as f32);
        let p = [vec2(0., 0.), vec2(w, 0.), vec2(w, h), vec2(0., h)].map(|p| self.to_stage(i, p));
        (p[0].min(p[1]).min(p[2]).min(p[3]), p[0].max(p[1]).max(p[2]).max(p[3]))
    }
    /// Pixel collision. The sensing sprite may be hidden; the target must be visible.
    fn touching(&self, me: u32, other: &str) -> bool {
        if !self.names.iter().any(|n| n == other) { return false; }
        let (s, a) = (self.sid(other), self.get(me));
        let (lo, hi) = self.bounds(a);
        self.insts.iter().filter(|b| b.alive && b.visible && b.sprite == s && b.id != me).any(|b| {
            let (blo, bhi) = self.bounds(b);
            let (l, h) = (lo.max(blo).max(vec2(-240., -180.)), hi.min(bhi).min(vec2(240., 180.)));
            let mut y = l.y + 0.5;
            while y < h.y {
                let mut x = l.x + 0.5;
                while x < h.x { if self.opaque(a, vec2(x, y)) && self.opaque(b, vec2(x, y)) { return true; } x += 1.0; }
                y += 1.0;
            }
            false
        })
    }
    fn at_mouse(&self, id: u32) -> bool { let i = self.get(id); i.visible && self.opaque(i, mouse()) }
    /// Scratch fencing: keeps a strip of the sprite on stage.
    fn goto(&mut self, id: u32, x: f32, y: f32) {
        let mut i = self.get(id).clone();
        (i.x, i.y) = (x, y);
        let (lo, hi) = self.bounds(&i);
        let n = (((hi.x - lo.x).min(hi.y - lo.y)) / 2.0).floor().min(15.0);
        if hi.x < -240.0 + n { i.x += -240.0 + n - hi.x; }
        if lo.x > 240.0 - n { i.x -= lo.x - (240.0 - n); }
        if hi.y < -180.0 + n { i.y += -180.0 + n - hi.y; }
        if lo.y > 180.0 - n { i.y -= lo.y - (180.0 - n); }
        let m = self.at(id);
        (m.x, m.y) = (i.x, i.y);
    }
    fn mv(&mut self, id: u32, dx: f32, dy: f32) { let i = self.get(id); let (x, y) = (i.x + dx, i.y + dy); self.goto(id, x, y); }
    fn steps(&mut self, id: u32, n: f32) { let d = self.get(id).dir.to_radians(); self.mv(id, d.sin() * n, d.cos() * n); }
    fn turn(&mut self, id: u32, deg: f32) { let i = self.at(id); i.dir = wrap(i.dir + deg); }
    fn front(&mut self, id: u32) { self.order.retain(|&o| o != id); self.order.push(id); }
    fn forward(&mut self, id: u32, n: usize) {
        let p = self.order.iter().position(|&o| o == id).unwrap();
        self.order.remove(p);
        self.order.insert((p + n).min(self.order.len()), id);
    }
    fn create_clone(&mut self, of: u32) {
        if self.insts.iter().filter(|i| i.clone && i.alive).count() >= 300 { return; }
        let mut c = self.get(of).clone();
        c.id = self.next_id; self.next_id += 1; c.clone = true; c.say = None;
        let p = self.order.iter().position(|&o| o == of).unwrap();
        self.order.insert(p, c.id);
        self.clones.push(c.id);
        self.insts.push(c);
    }
    fn play(&mut self, name: &str, vol: f32) -> f32 {
        let Some((snd, secs)) = self.sounds.get(name) else { return 0.0 };
        if let Some(s) = snd { play_sound(s, PlaySoundParams { looped: false, volume: vol / 100.0 }); }
        *secs
    }
    fn stop_sounds(&mut self) {
        self.stop_gen += 1;
        for (s, _) in self.sounds.values() { if let Some(s) = s { stop_sound(s); } }
    }
    /// Hook: the original calls a vibration extension on death. No-op on desktop.
    fn vibrate(&self) {}
}

// ---------- cooperative "threads": one future per Scratch script ----------
type W = Rc<RefCell<World>>;
type Fut = Pin<Box<dyn Future<Output = ()>>>;
struct Yield(bool);
impl Future for Yield {
    type Output = ();
    fn poll(mut self: Pin<&mut Self>, _: &mut Context) -> Poll<()> {
        if self.0 { Poll::Ready(()) } else { self.0 = true; Poll::Pending }
    }
}
fn tick() -> Yield { Yield(false) }
async fn wait(w: &W, secs: f32) {
    let end = w.borrow().frame + (secs * 30.0).ceil() as u32;
    loop { tick().await; if w.borrow().frame >= end { break; } }
}
/// "play sound until done"; ends early on "stop all sounds".
async fn play_wait(w: &W, name: &str, vol: f32) {
    let (gen, secs) = { let mut g = w.borrow_mut(); let s = g.play(name, vol); (g.stop_gen, s) };
    let end = w.borrow().frame + (secs * 30.0).ceil() as u32;
    loop { tick().await; let g = w.borrow(); if g.frame >= end || g.stop_gen != gen { break; } }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum S {
    StageDie, StageGo, Key7, StageStart, Title, MusicVol,
    PlayerDie, PlayerAnim, PlayerFollow, PlayerGoIdk, SfxVol,
    HitGo, HitDebug, Physics, Jump, Walk, Hide,
    KillWait, KillFollow, KillVibrate,
    BgClone, BgGo, BgStopDie, DeleteOnGo,
    ScoreClone, ScoreCount, ScoreReset, ScoreQ, ScoreStart,
    RHit, MobileClone, MobileHover, MobileSpawn,
    CarClone, CarGo, CarSpawn, CarStart,
    BgbClone, BgbGo, Thumb, ThumbStart, Bang, BigBang, Flash,
    Instr, Whirl, DanSize, DanMove, CloudClone, CloudSpawn, Ant, AntSay,
    RocketClone, AddRocket, BtnHover, BtnClick, BtnFront, BtnVol,
}
/// Which scripts each sprite has for an event.
fn hats(sprite: &str, ev: &str) -> Vec<S> {
    use S::*;
    match (sprite, ev) {
        ("Stage", "die") => vec![StageDie], ("Stage", "go") => vec![StageGo], ("Stage", "key7") => vec![Key7],
        ("Stage", "Game start") => vec![StageStart], ("Stage", "flag") => vec![Title, MusicVol],
        ("player (profilesss)", "die") => vec![PlayerDie], ("player (profilesss)", "go") => vec![PlayerAnim, PlayerFollow],
        ("player (profilesss)", "GO IDK") => vec![PlayerGoIdk], ("player (profilesss)", "flag") => vec![SfxVol],
        ("hitbox", "go") => vec![HitGo], ("hitbox", "Game start") => vec![HitDebug, Physics, Jump, Walk], ("hitbox", "flag") => vec![Hide],
        ("kill hitbox", "flag") => vec![Hide], ("kill hitbox", "go") => vec![KillWait],
        ("kill hitbox", "Game start") => vec![KillFollow], ("kill hitbox", "die") => vec![KillVibrate],
        ("bg", "clone") => vec![BgClone], ("bg", "die") => vec![BgStopDie], ("bg", "go") => vec![DeleteOnGo, BgGo],
        ("score", "key_q") => vec![ScoreQ], ("score", "clone") => vec![ScoreClone], ("score", "reset") => vec![ScoreReset],
        ("score", "go") => vec![ScoreCount], ("score", "Game start") => vec![ScoreStart],
        ("r hitbox", "flag") => vec![Hide], ("r hitbox", "Game start") => vec![RHit],
        ("mobile", "clone") => vec![MobileClone, MobileHover], ("mobile", "Game start") => vec![MobileSpawn],
        ("car", "clone") => vec![CarClone], ("car", "die") => vec![BgStopDie], ("car", "go") => vec![DeleteOnGo, CarGo],
        ("car", "thththth") => vec![CarSpawn], ("car", "Game start") => vec![CarStart],
        ("BGB", "clone") => vec![BgbClone], ("BGB", "die") => vec![BgStopDie], ("BGB", "go") => vec![DeleteOnGo, BgbGo],
        ("thumb", "flag") => vec![Thumb], ("thumb", "Game start") => vec![ThumbStart],
        ("Sprite3", "bang") => vec![Bang], ("Sprite3", "big bang") => vec![BigBang], ("Sprite3", "Game start") => vec![Flash],
        ("instructions", "Game start") => vec![Instr, Whirl],
        ("Daniel goes fast", "Game start") => vec![DanSize, DanMove],
        ("Sprite4", "clone") => vec![CloudClone], ("Sprite4", "Game start") => vec![CloudSpawn],
        ("ant :)", "flag") => vec![Ant], ("ant :)", "Game start") => vec![AntSay],
        ("rocket", "clone") => vec![RocketClone], ("add rocket", "rocket") => vec![AddRocket], ("add rocket", "flag") => vec![Hide],
        ("Sprite5", "flag") => vec![BtnHover, BtnFront, BtnVol], ("Sprite5", "click") => vec![BtnClick],
        _ => vec![],
    }
}

macro_rules! m { ($w:ident) => { $w.borrow_mut() } }
async fn script(w: W, me: u32, s: S) {
    use KeyCode::{Key2, Key7, Left, Right, Up, A, D};
    let left = |g: &World| key(A) || key(Left) || g.v.a == 1;
    let right = |g: &World| key(D) || key(Right) || g.v.d == 1;
    let up = |g: &World| key(KeyCode::W) || key(Up) || g.v.w == 1;
    match s {
        S::StageDie | S::StageGo => {} // music pitch effect: macroquad cannot change pitch
        S::Key7 => if key(Key2) { let mut g = m!(w); g.v.music = 100.0; g.stop_sounds(); },
        S::StageStart => {
            { let mut g = m!(w); g.v.started = true; g.stop_sounds(); g.casts.push("go"); g.v.music = rnd(0, 100) as f32; }
            loop { let v = w.borrow().v.music_vol; play_wait(&w, "Fast", v).await; }
        }
        S::Title => {
            { let mut g = m!(w); g.casts.push("Tittle screen"); g.v.started = false; }
            while !w.borrow().v.started { let v = w.borrow().v.music_vol; play_wait(&w, "The Beauty of Maths by  Meydän", v).await; }
        }
        S::MusicVol => loop {
            { let g = w.borrow(); for n in ["Fast", "The Beauty of Maths by  Meydän"] { if let Some((Some(s), _)) = g.sounds.get(n) { set_sound_volume(s, g.v.music_vol / 100.0); } } }
            tick().await;
        },
        S::SfxVol => loop { { let g = w.borrow(); if let Some((Some(s), _)) = g.sounds.get("punch") { set_sound_volume(s, g.v.sfx_vol / 100.0); } } tick().await; },
        S::PlayerDie => {
            { let mut g = m!(w); let h = g.original("hitbox"); let (x, y) = (g.get(h).x, g.get(h).y); g.goto(me, x, y); g.stops = true;
              let v = g.v.sfx_vol; g.play("punch", v); g.casts.push("big bang"); g.set_costume(me, "costume12"); g.at(me).dir = 180.0; }
            for _ in 0..8 { { let mut g = m!(w); g.turn(me, -20.0); g.steps(me, -20.0); g.mv(me, -10.0, 0.0); } tick().await; }
            m!(w).casts.push("GO IDK");
            while !w.borrow().touching(me, "r hitbox") { { let mut g = m!(w); g.steps(me, -25.0); g.mv(me, -10.0, 0.0); } tick().await; }
            { let mut g = m!(w); g.steps(me, -25.0); let v = g.v.sfx_vol; g.play("punch", v); g.casts.push("bang"); }
            for _ in 0..5 { m!(w).mv(me, -15.0, 0.0); tick().await; }
            m!(w).at(me).dir = 20.0;
            for _ in 0..2 { { let mut g = m!(w); g.turn(me, 1.0); g.mv(me, -9.0, 0.0); } tick().await; }
            for _ in 0..5 { { let mut g = m!(w); g.turn(me, 5.0); g.mv(me, -5.0, -1.0); } tick().await; }
            for _ in 0..5 { { let mut g = m!(w); g.turn(me, 10.0); g.mv(me, 0.0, -5.0); } tick().await; }
            m!(w).casts.push("bang");
            let v = w.borrow().v.sfx_vol; play_wait(&w, "punch", v).await;
        }
        S::PlayerAnim => {
            { let mut g = m!(w); let i = g.at(me); (i.ghost, i.bright, i.color, i.whirl, i.dir) = (0., 0., 0., 0., 90.); }
            loop {
                let frames: &[u32] = if right(&w.borrow()) { &[8, 9, 10, 11] } else { &[2, 3, 4, 5, 6] };
                for f in frames { m!(w).set_costume(me, &format!("costume{f}")); wait(&w, 0.05).await; }
                tick().await;
            }
        }
        S::PlayerFollow | S::KillFollow => loop {
            { let mut g = m!(w); let h = g.original("hitbox"); let (x, y) = (g.get(h).x, g.get(h).y); g.goto(me, x, y);
              if s == S::KillFollow { g.at(me).ghost = if key(Key7) { 0.0 } else { 100.0 }; g.front(me); } }
            tick().await;
        },
        S::PlayerGoIdk => { wait(&w, 2.0).await; let mut g = m!(w); g.stops = true; g.casts.push("go"); }
        S::HitGo => { let mut g = m!(w); g.goto(me, -178.0, -42.0); g.v.speed = 0.0; }
        S::HitDebug => loop { m!(w).debug = key(Key7); tick().await; },
        S::Physics => loop {
            { let mut g = m!(w); g.v.gravity -= 1.0; let gr = g.v.gravity; g.mv(me, 0.0, gr);
              if g.touching(me, "r hitbox") || g.touching(me, "car") { g.v.gravity = 5.0; }
              let sp = g.v.speed; g.mv(me, sp, 0.0); g.at(me).ghost = if key(Key7) { 0.0 } else { 100.0 }; g.front(me); }
            tick().await;
        },
        S::Jump => loop {
            if up(&w.borrow()) {
                m!(w).v.gravity = 20.0;
                loop { let done = { let g = w.borrow(); !up(&g) && (g.touching(me, "r hitbox") || g.touching(me, "car")) }; if done { break; } tick().await; }
            }
            tick().await;
        },
        S::Walk => loop {
            if left(&w.borrow()) {
                while left(&w.borrow()) { { let mut g = m!(w); if g.v.speed > -10.0 { g.v.speed -= 1.0; } } tick().await; }
                while w.borrow().v.speed != 0.0 { m!(w).v.speed += 1.0; tick().await; }
            }
            if right(&w.borrow()) {
                while right(&w.borrow()) { { let mut g = m!(w); if g.v.speed < 10.0 { g.v.speed += 1.0; } } tick().await; }
                while w.borrow().v.speed != 0.0 { m!(w).v.speed -= 1.0; tick().await; }
            }
            tick().await;
        },
        S::Hide => m!(w).at(me).visible = false,
        S::KillWait => {
            loop { let hit = { let g = w.borrow(); g.touching(me, "car") || g.touching(me, "rocket") }; if hit { break; } tick().await; }
            m!(w).casts.push("die");
        }
        S::KillVibrate => w.borrow().vibrate(),
        S::BgClone => {
            { let mut g = m!(w); g.at(me).visible = true;
              if ["costume2", "costume3", "costume10"].contains(&g.name_of(me).as_str()) { g.at(me).color = rnd(0, 200) as f32; } else { g.forward(me, 2); }
              g.goto(me, 686.0, -125.0); }
            for _ in 0..150 { m!(w).steps(me, -10.0); tick().await; }
            m!(w).at(me).alive = false;
        }
        S::BgStopDie => m!(w).stops = true,
        S::DeleteOnGo => { let mut g = m!(w); if g.get(me).clone { g.at(me).alive = false; } }
        S::BgGo => {
            { let mut g = m!(w); g.goto(me, 0.0, -125.0); g.set_costume(me, "costume1"); }
            loop {
                wait(&w, 0.5).await;
                { let mut g = m!(w); g.set_costume(me, " "); g.create_clone(me);
                  if rnd(0, 1) == 1 { g.costume_num(me, rnd(3, 11)); g.create_clone(me); }
                  g.set_costume(me, "costume1"); }
                tick().await;
            }
        }
        S::ScoreClone => loop {
            { let mut g = m!(w); g.at(me).visible = true;
              let txt = g.v.score.to_string(); let idx = g.get(me).idx;
              if let Some(c) = txt.chars().nth(idx.wrapping_sub(1)) { g.set_costume(me, &format!("text-{c}")); }
              let x = (idx as f32 - 0.5 - txt.len() as f32 / 2.0) * g.get(me).size / 4.0;
              g.goto(me, x, 100.0); }
            tick().await;
        },
        S::ScoreCount => {
            m!(w).v.score = 0;
            loop {
                wait(&w, 1.0).await;
                { let mut g = m!(w); g.v.score += 1; g.casts.push("reset"); }
                tick().await; // let "reset" delete the old digits first
                { let mut g = m!(w); for n in 1..=g.v.score.to_string().len() { g.at(me).idx = n; g.create_clone(me); let dx = g.get(me).size / 2.0; g.mv(me, dx, 0.0); } }
            }
        }
        S::ScoreReset => { let mut g = m!(w); if g.get(me).clone { g.at(me).alive = false; } }
        S::ScoreQ | S::ScoreStart => m!(w).goto(me, 0.0, 100.0),
        S::RHit => loop { { let mut g = m!(w); g.at(me).visible = true; g.front(me); g.at(me).ghost = 100.0; } tick().await; },
        S::MobileClone => loop {
            { let mut g = m!(w); g.at(me).visible = true; g.front(me);
              let (held, d) = (is_mouse_button_down(MouseButton::Left) && g.at_mouse(me), g.get(me).dir);
              let k = if d == 90.0 { key(D) || key(Right) } else if d == 0.0 { key(KeyCode::W) || key(Up) } else { key(A) || key(Left) };
              let on = held || k;
              if d == 90.0 { g.v.d = on as i32 } else if d == 0.0 { g.v.w = on as i32 } else if d == -90.0 { g.v.a = on as i32 }
              let i = g.at(me); i.bright = if on { (i.bright + 10.0).min(100.0) } else { 0.0 }; }
            tick().await;
        },
        S::MobileHover => loop {
            { let mut g = m!(w); let t = if g.at_mouse(me) { 120.0 } else { 100.0 }; let i = g.at(me); i.size += (t - i.size) / 5.0; }
            tick().await;
        },
        S::MobileSpawn => for (x, d) in [(-231.0, 90.0), (-294.0, 0.0), (-354.0, -90.0)] { let mut g = m!(w); g.goto(me, x, -155.0); g.at(me).dir = d; g.create_clone(me); },
        S::CarClone => {
            let special = { let mut g = m!(w); g.at(me).visible = true; g.at(me).color = rnd(0, 200) as f32; g.name_of(me) == "costume6" };
            let step = if special { let mut g = m!(w); g.at(me).color = 0.0; let y = rnd(-44, 148) as f32; g.goto(me, 528.0, y); -20.0 }
                       else { m!(w).goto(me, 528.0, -60.0); -10.0 };
            let mut frames = 0; // frame cap in case PNG bounds differ from the SVG bounds
            while w.borrow().get(me).x > -528.0 && frames < 130 {
                { let mut g = m!(w); if special { g.costume_num(me, rnd(6, 11)); } g.mv(me, step, 0.0); }
                frames += 1; tick().await;
            }
            m!(w).at(me).alive = false;
        }
        S::CarGo | S::CarSpawn => {
            if s == S::CarSpawn { m!(w).v.go = 1; } else if w.borrow().v.go != 1 { return; }
            for (hi, n) in [(5, 30), (6, 30)] {
                for _ in 0..n { { let mut g = m!(w); g.costume_num(me, rnd(2, hi)); g.create_clone(me); } let t = rand::gen_range(0.5, 3.0); wait(&w, t).await; }
            }
            let mut n = 0;
            while s == S::CarSpawn || n < 30 {
                { let mut g = m!(w); g.costume_num(me, rnd(2, 6)); g.create_clone(me); }
                wait(&w, rnd(2, 3) as f32).await; m!(w).casts.push("rocket"); n += 1; tick().await;
            }
        }
        S::CarStart => m!(w).v.go = 0,
        S::BgbClone => {
            { let mut g = m!(w); g.at(me).visible = true; g.costume_num(me, rnd(1, 23)); g.goto(me, 580.0, 60.0); }
            let mut frames = 0;
            while w.borrow().get(me).x > -580.0 && frames < 232 { m!(w).mv(me, -5.0, 0.0); frames += 1; tick().await; }
            m!(w).at(me).alive = false;
        }
        S::BgbGo => loop { m!(w).create_clone(me); wait(&w, rnd(2, 3) as f32).await; },
        S::Thumb => m!(w).at(me).visible = true,
        S::ThumbStart => loop { { let mut g = m!(w); g.at(me).visible = true; g.front(me); g.at(me).ghost = 100.0; g.set_costume(me, "costume8"); } tick().await; },
        S::Bang => { let mut g = m!(w); let i = g.at(me); i.bright = -50.0; i.ghost = (i.ghost - 50.0).max(0.0); }
        S::BigBang => { let mut g = m!(w); let i = g.at(me); i.bright = -80.0; i.ghost = (i.ghost - 90.0).max(0.0); }
        S::Flash => {
            m!(w).at(me).ghost = 100.0;
            loop { { let mut g = m!(w); g.goto(me, 0.0, 0.0); let i = g.at(me); i.ghost = (i.ghost + 3.0).min(100.0); i.bright = (i.bright + 3.0).min(100.0); } tick().await; }
        }
        S::Instr => {
            m!(w).at(me).visible = false;
            wait(&w, 2.5).await;
            m!(w).at(me).visible = true;
            for c in ["costume1", "costume2"] { // costume3 is username-gated (Nullify_Scratch)
                { let mut g = m!(w); g.set_costume(me, c); g.at(me).bright = 100.0; }
                for _ in 0..10 { m!(w).at(me).bright -= 10.0; tick().await; }
                wait(&w, 1.0).await;
            }
            for _ in 0..10 { { let mut g = m!(w); let i = g.at(me); i.bright += 10.0; i.ghost = (i.ghost + 10.0).min(100.0); } tick().await; }
            let mut g = m!(w); g.at(me).visible = false; g.casts.push("thththth");
        }
        S::Whirl => loop { for v in [2.0, 0.0, -2.0] { m!(w).at(me).whirl = v; wait(&w, 0.0).await; } },
        S::DanSize => { m!(w).at(me).size = 150.0; for _ in 0..5 { m!(w).at(me).size -= 10.0; tick().await; } }
        S::DanMove => {
            { let mut g = m!(w); g.at(me).visible = true; g.goto(me, 0.0, 95.0); g.at(me).bright = 100.0; }
            for _ in 0..10 { m!(w).at(me).bright -= 10.0; tick().await; }
            wait(&w, 1.5).await;
            for _ in 0..3 { m!(w).mv(me, 141.0, 0.0); tick().await; }
            m!(w).at(me).visible = false;
        }
        S::CloudClone => {
            { let mut g = m!(w); g.at(me).visible = true; let y = rnd(55, 141) as f32; g.goto(me, 378.0, y); g.costume_num(me, rnd(1, 6)); g.at(me).bright = rnd(0, 10) as f32; }
            let mut frames = 0;
            while w.borrow().get(me).x > -378.0 && frames < 760 { m!(w).mv(me, -(rnd(1, 2) as f32), 0.0); frames += 1; tick().await; }
            m!(w).at(me).alive = false;
        }
        S::CloudSpawn => loop { m!(w).create_clone(me); wait(&w, rnd(2, 3) as f32).await; },
        S::Ant => {
            { let mut g = m!(w); g.at(me).visible = false; g.at(me).left_right = true; }
            loop {
                { let mut g = m!(w); if !(g.touching(me, "hitbox") || g.touching(me, "player (profilesss)")) {
                    let p = g.original("player (profilesss)"); let (dx, dy) = (g.get(p).x - g.get(me).x, g.get(p).y - g.get(me).y);
                    g.at(me).dir = dx.atan2(dy).to_degrees(); g.steps(me, rnd(1, 5) as f32); } }
                tick().await;
            }
        }
        S::AntSay => {
            while w.borrow().v.score != 100 { tick().await; }
            { let mut g = m!(w); g.at(me).visible = true; g.at(me).ghost = 100.0; }
            for _ in 0..10 { m!(w).at(me).ghost -= 10.0; tick().await; }
            { let mut g = m!(w); let end = g.frame + 60; g.at(me).say = Some(("hi I'm an ant! :D".into(), end)); }
        }
        S::RocketClone => {
            { let mut g = m!(w); g.play("recording2", 100.0); g.at(me).visible = true; let a = g.original("add rocket"); let x = g.get(a).x; g.goto(me, x, 468.0); }
            let mut frames = 0;
            while !w.borrow().touching(me, "r hitbox") && frames < 40 { { let mut g = m!(w); g.mv(me, 0.0, -30.0); g.costume_num(me, rnd(1, 6)); } frames += 1; tick().await; }
            { let mut g = m!(w); g.play("recording3", 100.0); g.set_costume(me, "costume2"); }
            while w.borrow().name_of(me) != "costume14" { { let mut g = m!(w); let n = g.get(me).costume as i32 + 2; g.costume_num(me, n); } wait(&w, 0.05).await; }
            m!(w).at(me).alive = false;
        }
        S::AddRocket => {
            { let mut g = m!(w); let h = g.original("hitbox"); let x = g.get(h).x; g.goto(me, x, -128.0); g.play("Alert2", 100.0); g.set_costume(me, "costume1"); }
            for _ in 0..5 { m!(w).at(me).visible = true; wait(&w, 0.05).await; m!(w).at(me).visible = false; wait(&w, 0.05).await; }
            let mut g = m!(w); let r = g.original("rocket"); g.create_clone(r);
        }
        S::BtnHover => loop { { let mut g = m!(w); let c = if g.at_mouse(me) { "2" } else { "1000000570" }; g.set_costume(me, c); } tick().await; },
        S::BtnClick => { let mut g = m!(w); g.at(me).visible = false; g.casts.push("Game start"); }
        S::BtnFront => loop { m!(w).front(me); tick().await; },
        S::BtnVol => { let mut g = m!(w); g.v.music_vol = 100.0; g.v.sfx_vol = 100.0; }
    }
}

struct Thread { inst: u32, s: S, fut: Option<Fut> }
fn start(w: &W, t: &mut Vec<Thread>, inst: u32, s: S) {
    let fut: Fut = Box::pin(script(w.clone(), inst, s));
    match t.iter_mut().find(|t| t.inst == inst && t.s == s) {
        Some(x) => x.fut = Some(fut), // restart, as Scratch does
        None => t.push(Thread { inst, s, fut: Some(fut) }),
    }
}
fn fire(w: &W, t: &mut Vec<Thread>, ev: &str) {
    let list: Vec<(u32, Vec<S>)> = { let g = w.borrow(); g.order.iter().rev().map(|&id| (id, hats(&g.names[g.get(id).sprite], ev))).collect() };
    for (id, scripts) in list { for s in scripts { start(w, t, id, s); } }
}

fn noop_waker() -> Waker {
    fn clone(_: *const ()) -> RawWaker { RawWaker::new(std::ptr::null(), &VT) }
    fn noop(_: *const ()) {}
    static VT: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
    unsafe { Waker::from_raw(clone(std::ptr::null())) }
}

fn step(w: &W, t: &mut Vec<Thread>) {
    let waker = noop_waker();
    let mut cx = Context::from_waker(&waker);
    let mut i = 0;
    while i < t.len() {
        let (inst, s) = (t[i].inst, t[i].s);
        let alive = w.borrow().insts.iter().any(|x| x.id == inst && x.alive);
        if let (true, Some(mut f)) = (alive, t[i].fut.take()) {
            if f.as_mut().poll(&mut cx).is_pending() { t[i].fut = Some(f); }
        }
        let (casts, clones, stops) = { let mut g = w.borrow_mut(); (std::mem::take(&mut g.casts), std::mem::take(&mut g.clones), std::mem::take(&mut g.stops)) };
        if stops { for o in t.iter_mut() { if o.inst == inst && o.s != s { o.fut = None; } } }
        for id in clones {
            let scripts = { let g = w.borrow(); hats(&g.names[g.get(id).sprite], "clone") };
            for s in scripts { start(w, t, id, s); }
        }
        for c in casts { fire(w, t, c); }
        i += 1;
    }
    let mut g = w.borrow_mut();
    g.insts.retain(|x| x.alive);
    let ids: std::collections::HashSet<u32> = g.insts.iter().map(|x| x.id).collect();
    g.order.retain(|id| ids.contains(id));
    t.retain(|x| x.fut.is_some() && ids.contains(&x.inst));
    g.frame += 1;
}

fn asset(name: &str) -> Option<&'static [u8]> { ASSETS.iter().find(|a| a.0 == name).map(|a| a.1) }

async fn load() -> World {
    let p: Value = serde_json::from_str(PROJECT).unwrap();
    let mut w = World { names: vec![], costumes: vec![], insts: vec![], order: vec![], next_id: 0,
        v: Vars { gravity: -2.0, speed: -7.0, go: 1, music_vol: 100.0, sfx_vol: 100.0, ..Default::default() },
        frame: 0, debug: false, casts: vec![], clones: vec![], stops: false, sounds: HashMap::new(), stop_gen: 0 };
    let mut layers = vec![];
    for (n, t) in p["targets"].as_array().unwrap().iter().enumerate() {
        let f = |k: &str, d: f64| t[k].as_f64().unwrap_or(d) as f32;
        w.names.push(t["name"].as_str().unwrap().into());
        let mut cs = vec![];
        for c in t["costumes"].as_array().unwrap() {
            let bitmap = c["dataFormat"] == "png";
            let res = if bitmap { c["bitmapResolution"].as_f64().unwrap_or(1.0) as f32 } else { SVG_PNG_SCALE };
            let file = format!("{}.png", c["assetId"].as_str().unwrap());
            let img = match asset(&file) {
                Some(b) => Image::from_file_with_format(b, Some(ImageFormat::Png)).unwrap(),
                None => Image::gen_image_color(24, 24, MAGENTA), // missing file placeholder
            };
            let center = vec2(c["rotationCenterX"].as_f64().unwrap() as f32, c["rotationCenterY"].as_f64().unwrap() as f32) * if bitmap { 1.0 } else { res };
            cs.push(Costume { name: c["name"].as_str().unwrap().into(), center, res, tex: Texture2D::from_image(&img), img });
        }
        w.costumes.push(cs);
        for s in t["sounds"].as_array().unwrap() {
            let name = s["name"].as_str().unwrap().to_string();
            if w.sounds.contains_key(&name) { continue; }
            // Audio hook: put assets/<assetId>.wav in the folder (convert .mp3 to .wav).
            let snd = match asset(&format!("{}.wav", s["assetId"].as_str().unwrap())) { Some(b) => load_sound_from_bytes(b).await.ok(), None => None };
            let secs = s["sampleCount"].as_f64().unwrap() / s["rate"].as_f64().unwrap();
            w.sounds.insert(name, (snd, secs as f32));
        }
        let stage = n == 0;
        w.insts.push(Inst { id: n as u32, sprite: n, clone: false, alive: true, x: f("x", 0.0), y: f("y", 0.0), dir: f("direction", 90.0),
            size: f("size", 100.0), costume: f("currentCostume", 0.0) as usize, visible: stage || t["visible"] == true,
            left_right: t["rotationStyle"] == "left-right", ghost: 0.0, bright: 0.0, color: 0.0, whirl: 0.0, idx: 0, say: None });
        layers.push((t["layerOrder"].as_i64().unwrap_or(0), n as u32));
    }
    layers.sort();
    w.order = layers.iter().map(|l| l.1).collect();
    w.next_id = w.insts.len() as u32;
    w
}

const VERT: &str = "#version 100
attribute vec3 position; attribute vec2 texcoord; attribute vec4 color0;
varying lowp vec2 uv; varying lowp vec4 col;
uniform mat4 Model; uniform mat4 Projection;
void main() { gl_Position = Projection * Model * vec4(position, 1.0); col = color0 / 255.0; uv = texcoord; }";
const FRAG: &str = "#version 100
precision mediump float;
varying lowp vec2 uv; varying lowp vec4 col; uniform sampler2D Texture;
uniform vec3 fx; // color, brightness, whirl
void main() {
  vec2 d = uv - 0.5; float k = max(1.0 - length(d) * 2.0, 0.0); float a = -radians(fx.z) * k * k;
  vec2 t = vec2(cos(a) * d.x - sin(a) * d.y, sin(a) * d.x + cos(a) * d.y) + 0.5;
  vec4 c = texture2D(Texture, t);
  vec3 ax = vec3(0.57735); float h = fx.x / 200.0 * 6.28318;
  vec3 rgb = c.rgb * cos(h) + cross(ax, c.rgb) * sin(h) + ax * dot(ax, c.rgb) * (1.0 - cos(h));
  gl_FragColor = vec4(clamp(rgb + fx.y / 100.0, 0.0, 1.0), c.a * col.a);
}";

fn draw(w: &World, mat: &macroquad::material::Material) {
    clear_background(WHITE);
    let (sw, sh) = (screen_width(), screen_height());
    let screen = |p: Vec2| vec2((p.x + 240.0) / 480.0 * sw, (180.0 - p.y) / 360.0 * sh);
    for i in w.order.iter().map(|&id| w.get(id)).filter(|i| i.visible) {
        let c = w.cos(i);
        let (cw, ch) = (c.img.width as f32, c.img.height as f32);
        let color = Color::new(1.0, 1.0, 1.0, 1.0 - i.ghost.clamp(0.0, 100.0) / 100.0);
        let vertices = [(0., 0.), (1., 0.), (1., 1.), (0., 1.)].map(|(u, v)| {
            let p = screen(w.to_stage(i, vec2(u * cw, v * ch)));
            Vertex::new(p.x, p.y, 0.0, u, v, color)
        }).to_vec();
        mat.set_uniform("fx", vec3(i.color, i.bright, i.whirl));
        gl_use_material(mat);
        draw_mesh(&Mesh { vertices, indices: vec![0, 1, 2, 0, 2, 3], texture: Some(c.tex.clone()) });
        gl_use_default_material();
        if let Some((text, end)) = &i.say {
            if w.frame < *end {
                let p = screen(vec2(i.x + 10.0, i.y + 30.0));
                draw_rectangle(p.x - 6.0, p.y - 20.0, measure_text(text, None, 24, 1.0).width + 12.0, 28.0, LIGHTGRAY);
                draw_text(text, p.x, p.y, 24.0, BLACK);
            }
        }
    }
    if w.debug {
        for (n, (label, val)) in [("speed", w.v.speed), ("old music or new music", w.v.music), ("gravity", w.v.gravity)].iter().enumerate() {
            let y = 10.0 + n as f32 * 30.0;
            draw_rectangle(8.0, y, 300.0, 26.0, ORANGE);
            draw_text(label, 14.0, y + 18.0, 20.0, WHITE);
            draw_rectangle(240.0, y + 3.0, 62.0, 20.0, WHITE);
            draw_text(&val.to_string(), 246.0, y + 18.0, 20.0, BLUE);
        }
    }
}

fn conf() -> Conf { Conf { window_title: "Scratch Game".into(), window_width: 960, window_height: 720, high_dpi: true, ..Default::default() } }

#[macroquad::main(conf)]
async fn main() {
    rand::srand(macroquad::miniquad::date::now() as u64);
    let mat = load_material(
        ShaderSource::Glsl { vertex: VERT, fragment: FRAG },
        MaterialParams {
            uniforms: vec![UniformDesc::new("fx", UniformType::Float3)],
            pipeline_params: PipelineParams {
                color_blend: Some(BlendState::new(Equation::Add, BlendFactor::Value(BlendValue::SourceAlpha), BlendFactor::OneMinusValue(BlendValue::SourceAlpha))),
                ..Default::default()
            },
            ..Default::default()
        },
    ).unwrap();
    let w: W = Rc::new(RefCell::new(load().await));
    let mut threads = vec![];
    fire(&w, &mut threads, "flag");
    let mut acc = 0.0;
    let mut clicked = false;
    let (mut k7, mut kq) = (false, false);
    loop {
        // latch presses so none are lost between 30 Hz logic ticks
        clicked |= is_mouse_button_pressed(MouseButton::Left);
        k7 |= is_key_pressed(KeyCode::Key7);
        kq |= is_key_pressed(KeyCode::Q);
        acc = (acc + get_frame_time()).min(0.2);
        while acc >= 1.0 / 30.0 {
            acc -= 1.0 / 30.0;
            if std::mem::take(&mut k7) { fire(&w, &mut threads, "key7"); }
            if std::mem::take(&mut kq) { fire(&w, &mut threads, "key_q"); }
            if std::mem::take(&mut clicked) {
                let hit = { let g = w.borrow(); let hit = g.order.iter().rev().copied().find(|&id| g.get(id).sprite != 0 && g.at_mouse(id)).map(|id| (id, hats(&g.names[g.get(id).sprite], "click"))); hit };
                if let Some((id, scripts)) = hit { for s in scripts { start(&w, &mut threads, id, s); } }
            }
            step(&w, &mut threads);
        }
        draw(&w.borrow(), &mat);
        next_frame().await;
    }
}
