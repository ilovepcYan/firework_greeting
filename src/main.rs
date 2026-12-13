use font_kit::family_name::FamilyName;
use font_kit::handle::Handle;
use font_kit::properties::Properties;
use font_kit::source::SystemSource;
use macroquad::audio::{load_sound_from_bytes, play_sound, PlaySoundParams, Sound};
use macroquad::prelude::*;
use std::f32::consts::TAU;

const START_DELAY: f32 = 3.0;
const WAVES_BEFORE_TEXT: u32 = 2;
const WAVE_INTERVAL: f32 = 15.0;
const DEFAULT_TEXT: &str = "祝各位2027新年快樂";
const ROCKET_GRAVITY: f32 = 85.0;
const SPARK_GRAVITY: f32 = 16.0;

#[derive(Clone, Copy)]
enum AppState {
    Waiting,
    Delaying(f32),
    Running,
}

#[derive(Clone, Copy)]
enum SparkKind {
    Chrysanthemum,
    Kamuro,
    Crackling,
}

fn parse_cli_args() -> (bool, String) {
    let mut should_pause = false;
    let mut words: Vec< String > = Vec::new();
    for item in std::env::args().skip(1) {
        if item == "-p" {
            should_pause = true;
        } else {
            words.push(item);
        }
    }
    let text = if words.is_empty() {
        DEFAULT_TEXT.to_owned()
    } else {
        words.join(" ")
    };
    (should_pause, text)
}

// 動態向作業系統查詢字型（不寫死路徑），優先「康熙字典体（全字库）」，備援「微軟正黑體」
async fn load_system_font() -> Option<Font> {
    let source = SystemSource::new();
    let targets = [
        FamilyName::Title("康熙字典体（全字库）".to_string()),
        FamilyName::Title("康熙字典体".to_string()),
        FamilyName::Title("Microsoft JhengHei".to_string()),
        FamilyName::Title("微軟正黑體".to_string()),
    ];

    for family in targets {
        if let Ok(handle) = source.select_best_match(&[family], &Properties::new()) {
            let bytes_opt = match handle {
                Handle::Path { path, .. } => std::fs::read(path).ok(),
                Handle::Memory { bytes, .. } => Some(bytes.to_vec()),
            };
            if let Some(bytes) = bytes_opt {
                if let Ok(font) = load_ttf_font_from_bytes(&bytes) {
                    return Some(font);
                }
            }
        }
    }
    None
}

// ============================================================================
// 即時程序化音效合成器
// ============================================================================

fn encode_wav(samples: &[f32], rate: u32) -> Vec<u8> {
    let len = (samples.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + len as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + len).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&len.to_le_bytes());
    for &s in samples {
        w.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    w
}

fn gen_launch_wav(pitch: f32) -> Vec<u8> {
    let rate = 44100u32;
    let dur = 1.15f32;
    let n = (rate as f32 * dur) as usize;
    let (mut phase, mut prev) = (0.0f32, 0.0f32);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let p = (i as f32 / rate as f32) / dur;
        let env = (p * 12.0).min(1.0) * (1.0 - p).powf(1.4);
        let noise = rand::gen_range(-1.0f32, 1.0f32);
        let hp = noise - prev * 0.85;
        prev = noise;
        phase = (phase + TAU * (380.0 + p.powf(1.3) * 970.0) * pitch / rate as f32) % TAU;
        out.push((hp * 0.35 + phase.sin() * 0.22 * (1.0 - p * 0.5)) * env * 0.75);
    }
    encode_wav(&out, rate)
}

fn gen_boom_wav(heavy: f32) -> Vec<u8> {
    let rate = 44100u32;
    let dur = 1.6 + heavy * 1.1;
    let n = (rate as f32 * dur) as usize;
    let (mut phase, mut lp) = (0.0f32, 0.0f32);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let t = i as f32 / rate as f32;
        let boom = {
            let freq = (135.0 - heavy * 30.0) * (-t * 9.0).exp() + 26.0;
            phase = (phase + TAU * freq / rate as f32) % TAU;
            (phase.sin() * 2.4).tanh() * (-t * (4.2 - heavy * 1.4)).exp() * 0.85
        };
        let noise = rand::gen_range(-1.0f32, 1.0f32);
        lp = lp * 0.92 + noise * 0.08;
        let rumble = lp * 3.8 * (-t * (2.6 - heavy * 0.8)).exp();
        let crackle = if rand::gen_range(0, 100) < 18 {
            noise * (-t * 5.5).exp() * 0.55
        } else {
            0.0
        };
        out.push((boom + rumble + crackle).tanh() * (1.0 - t / dur).powf(0.5) * 0.95);
    }
    encode_wav(&out, rate)
}

struct AudioBank {
    launches: Vec<Sound>,
    booms: Vec<Sound>,
}

impl AudioBank {
    async fn new() -> Self {
        let mut launches = Vec::new();
        for m in [0.85, 0.95, 1.05, 1.18] {
            if let Ok(s) = load_sound_from_bytes(&gen_launch_wav(m)).await {
                launches.push(s);
            }
        }
        let mut booms = Vec::new();
        for h in [0.1, 0.4, 0.75, 1.0] {
            if let Ok(s) = load_sound_from_bytes(&gen_boom_wav(h)).await {
                booms.push(s);
            }
        }
        Self { launches, booms }
    }
    fn play_launch(&self) {
        if !self.launches.is_empty() {
            let idx = rand::gen_range(0, self.launches.len());
            play_sound(
                &self.launches[idx],
                PlaySoundParams {
                    looped: false,
                    volume: rand::gen_range(0.18, 0.55),
                },
            );
        }
    }
    fn play_boom(&self, scale: f32) {
        if !self.booms.is_empty() {
            let base = ((scale * 3.0).round() as usize).min(self.booms.len() - 1);
            let idx = if rand::gen_range(0, 3) == 0 {
                rand::gen_range(0, self.booms.len())
            } else {
                base
            };
            let vol = ((0.30 + scale * 0.45) * rand::gen_range(0.65, 1.35)).clamp(0.22, 1.0);
            play_sound(
                &self.booms[idx],
                PlaySoundParams {
                    looped: false,
                    volume: vol,
                },
            );
        }
    }
}

// ============================================================================
// 物理粒子與軌跡系統
// ============================================================================

fn draw_trail(pts: &[Vec2], col: Color, alpha_scale: f32) {
    if pts.len() < 2 {
        return;
    }
    for i in 0..(pts.len() - 1) {
        let r = (i + 1) as f32 / pts.len() as f32;
        let mut c = col;
        c.a = r.powf(1.8) * 0.92 * alpha_scale;
        draw_line(
            pts[i].x,
            pts[i].y,
            pts[i + 1].x,
            pts[i + 1].y,
            1.0 + r * 3.2,
            c,
        );
    }
}

struct Rocket {
    pos: Vec2,
    vel: Vec2,
    color: Color,
    trail: Vec<Vec2>,
    fall_trigger: f32,
    target_char: Option<(usize, Vec2, f32, f32)>, // (字元索引, 目標座標, 已飛時間, 總飛行時間)
}

impl Rocket {
    fn new_normal(sw: f32, sh: f32) -> Self {
        let sx = rand::gen_range(sw * 0.18, sw * 0.82);
        let apex_y = rand::gen_range(sh * 0.08, sh * 0.32);
        let vy = -(2.0 * ROCKET_GRAVITY * (sh - apex_y).max(150.0)).sqrt();
        let vx = if sx < sw * 0.38 {
            rand::gen_range(85.0, 185.0)
        } else if sx > sw * 0.62 {
            rand::gen_range(-185.0, -85.0)
        } else if rand::gen_range(0, 2) == 0 {
            rand::gen_range(90.0, 185.0)
        } else {
            rand::gen_range(-185.0, -90.0)
        };
        let cols = [GOLD, ORANGE, YELLOW, SKYBLUE, PINK, RED, LIME, VIOLET];
        Self {
            pos: vec2(sx, sh),
            vel: vec2(vx, vy),
            color: cols[rand::gen_range(0, cols.len())],
            trail: vec![vec2(sx, sh)],
            fall_trigger: rand::gen_range(15.0, 50.0),
            target_char: None,
        }
    }

    fn new_text(idx: usize, target: Vec2, sw: f32, sh: f32) -> Self {
        let sx = (target.x + rand::gen_range(-140.0, 140.0)).clamp(sw * 0.10, sw * 0.90);
        let ft = 0.85f32;
        let vx = (target.x - sx) / ft;
        let vy = (target.y - sh - 0.5 * ROCKET_GRAVITY * ft * ft) / ft;
        Self {
            pos: vec2(sx, sh),
            vel: vec2(vx, vy),
            color: GOLD,
            trail: vec![vec2(sx, sh)],
            fall_trigger: 0.0,
            target_char: Some((idx, target, 0.0, ft)),
        }
    }

    fn update(&mut self, dt: f32, sw: f32, sh: f32) -> bool {
        self.vel.y += ROCKET_GRAVITY * dt;
        self.pos += self.vel * dt;
        self.trail.push(self.pos);
        if self.trail.len() > 75 {
            self.trail.remove(0);
        }

        if let Some((_, target, ref mut elapsed, ft)) = self.target_char {
            *elapsed += dt;
            if *elapsed >= ft {
                self.pos = target;
                return false;
            }
            return true;
        }

        let above_half = self.pos.y < sh * 0.46;
        let margin = sw * 0.10;
        if self.pos.x <= margin || self.pos.x >= sw - margin {
            self.pos.x = self.pos.x.clamp(margin, sw - margin);
            if !above_half {
                self.pos.y = sh * 0.32;
            }
            return false;
        }
        !(self.vel.y >= self.fall_trigger && above_half)
    }
}

struct FadingTrail {
    trail: Vec<Vec2>,
    color: Color,
    timer: f32,
}
struct Flash {
    pos: Vec2,
    max_r: f32,
    color: Color,
    life: f32,
    max_life: f32,
}
struct Smoke {
    pos: Vec2,
    vel: Vec2,
    r: f32,
    tint: Color,
    life: f32,
    max_life: f32,
}

struct Spark {
    pos: Vec2,
    vel: Vec2,
    c1: Color,
    c2: Color,
    size: f32,
    life: f32,
    max_life: f32,
    drag: f32,
    g_mult: f32,
    seed: f32,
    kind: SparkKind,
    split: bool,
    split_t: f32,
    trail: Vec<Vec2>,
    phase: f32,
}

fn spawn_explosion(
    center: Vec2,
    is_text: bool,
    sparks: &mut Vec<Spark>,
    flashes: &mut Vec<Flash>,
    smokes: &mut Vec<Smoke>,
    audio: &AudioBank,
) {
    if is_text {
        audio.play_boom(0.35);
        flashes.push(Flash {
            pos: center,
            max_r: 75.0,
            color: GOLD,
            life: 0.0,
            max_life: 0.35,
        });
        let cols = [GOLD, YELLOW, ORANGE, PINK, SKYBLUE, WHITE];
        for _ in 0..95 {
            let a = rand::gen_range(0.0, TAU);
            let spd = rand::gen_range(60.0, 220.0);
            sparks.push(Spark {
                pos: center,
                vel: vec2(a.cos() * spd, a.sin() * spd),
                c1: WHITE,
                c2: cols[rand::gen_range(0, cols.len())],
                size: rand::gen_range(2.0, 3.2),
                life: 0.0,
                max_life: rand::gen_range(1.4, 2.4),
                drag: 0.955,
                g_mult: rand::gen_range(0.6, 1.2),
                seed: rand::gen_range(0.0, TAU),
                kind: SparkKind::Chrysanthemum,
                split: false,
                split_t: 0.0,
                trail: vec![center],
                phase: rand::gen_range(0.0, TAU),
            });
        }
        return;
    }

    let dur: f32 = rand::gen_range(3.0, 30.0);
    let scale = ((dur - 3.0) / 27.0).clamp(0.0, 1.0);
    audio.play_boom(scale);
    let pals = [
        (GOLD, RED),
        (ORANGE, YELLOW),
        (RED, PURPLE),
        (SKYBLUE, VIOLET),
        (PINK, ORANGE),
        (LIME, GOLD),
        (MAGENTA, SKYBLUE),
    ];
    let (b1, e1) = pals[rand::gen_range(0, pals.len())];
    let (b2, e2) = pals[rand::gen_range(0, pals.len())];
    let fb_r = 65.0 + scale * 195.0;
    flashes.push(Flash {
        pos: center,
        max_r: fb_r,
        color: b1,
        life: 0.0,
        max_life: 0.30 + scale * 0.35,
    });
    for _ in 0..(4.0 + scale * 8.0) as usize {
        let a = rand::gen_range(0.0, TAU);
        let d = rand::gen_range(0.0, fb_r * 0.8);
        smokes.push(Smoke {
            pos: center + vec2(a.cos() * d, a.sin() * d),
            vel: vec2(rand::gen_range(-15.0, 15.0), rand::gen_range(-12.0, 5.0)),
            r: 40.0 + scale * 90.0,
            tint: b1,
            life: 0.0,
            max_life: (dur * 0.65).clamp(2.5, 16.0),
        });
    }
    let count = (180.0 + scale * 570.0) as usize;
    let max_spd = 220.0 + scale * 560.0;
    let (freq, l_phase, amp) = (
        rand::gen_range(2.0, 6.0),
        rand::gen_range(0.0, TAU),
        rand::gen_range(0.12, 0.32),
    );
    let kind = match rand::gen_range(0, 3) {
        0 => SparkKind::Chrysanthemum,
        1 => SparkKind::Kamuro,
        _ => SparkKind::Crackling,
    };
    for _ in 0..count {
        let th = rand::gen_range(0.0, TAU);
        let spd = max_spd
            * (1.0 + amp * (th * freq + l_phase).sin())
            * rand::gen_range(0.12f32, 1.0).powf(0.45)
            * rand::gen_range(0.65, 1.30);
        let p_life = dur * rand::gen_range(0.65, 1.15);
        let (c1, c2) = match rand::gen_range(0, 10) {
            0..=5 => (b1, e1),
            6..=8 => (b2, e2),
            _ => (WHITE, GOLD),
        };
        let split =
            matches!(kind, SparkKind::Crackling) || (scale > 0.35 && rand::gen_range(0, 100) < 28);
        sparks.push(Spark {
            pos: center,
            vel: vec2(th.cos() * spd, th.sin() * spd),
            c1,
            c2,
            size: (2.2 + scale * 2.2) * rand::gen_range(0.65, 1.35),
            life: 0.0,
            max_life: p_life,
            drag: rand::gen_range(0.948, 0.974) - scale * 0.006,
            g_mult: rand::gen_range(0.55, 1.45),
            seed: rand::gen_range(0.0, TAU),
            kind,
            split,
            split_t: p_life * rand::gen_range(0.25, 0.60),
            trail: vec![center],
            phase: rand::gen_range(0.0, TAU),
        });
    }
}
struct CharSlot {
    text: String,
    x: f32,
    y: f32,
    center: Vec2,
    launched: bool,
    revealed: bool,
    timer: f32,
}

type SlotList = Vec<CharSlot>;
type FloatList = Vec<f32>;
type RocketList = Vec<Rocket>;
type TrailList = Vec<FadingTrail>;
type SparkList = Vec<Spark>;
type FlashList = Vec<Flash>;
type SmokeList = Vec<Smoke>;

fn build_slots(msg: &str, font: Option<&Font>, sw: f32, sh: f32) -> (SlotList, u16) {
    let len = msg.chars().count().max(1) as f32;
    let fsize = (sw * 0.062).min((sw * 0.86) / len).clamp(28.0, 115.0) as u16;
    let full = measure_text(msg, font, fsize, 1.0);
    let mut slots: SlotList = Vec::new();
    let (mut cur_x, draw_y) = ((sw - full.width) * 0.5, sh * 0.66);

    for ch in msg.chars() {
        let s = ch.to_string();
        let w = measure_text(&s, font, fsize, 1.0).width;
        slots.push(CharSlot {
            text: s,
            x: cur_x,
            y: draw_y,
            center: vec2(cur_x + w * 0.5, draw_y - full.height * 0.35),
            launched: false,
            revealed: false,
            timer: 0.0,
        });
        cur_x += w;
    }
    (slots, fsize)
}

fn schedule_wave() -> FloatList {
    let mut t: FloatList = (0..10).map(|_| rand::gen_range(0.0f32, 5.0f32)).collect();
    t.sort_by(|a, b| a.partial_cmp(b).unwrap());
    t
}

fn window_conf() -> Conf {
    Conf {
        window_title: "Firework Greeting".to_owned(),
        fullscreen: true,
        ..Default::default()
    }
}

#[macroquad::main(window_conf)]
async fn main() {
    rand::srand(macroquad::miniquad::date::now() as u64);

    let (should_pause, msg) = parse_cli_args();
    let audio = AudioBank::new().await;
    let font = load_system_font().await;

    let mut rockets: RocketList = Vec::new();
    let mut trails: TrailList = Vec::new();
    let mut sparks: SparkList = Vec::new();
    let mut flashes: FlashList = Vec::new();
    let mut smokes: SmokeList = Vec::new();

    show_mouse(false);
    next_frame().await;

    let (init_w, init_h) = (screen_width(), screen_height());
    let (mut slots, mut fsize) = build_slots(&msg, font.as_ref(), init_w, init_h);
    let mut state = if should_pause { AppState::Waiting } else { AppState::Running };
    let (mut elapsed, mut cycle) = (0.0f32, 0.0f32);
    let mut wave_times: FloatList = schedule_wave();
    let text_start = WAVE_INTERVAL * (WAVES_BEFORE_TEXT as f32);

    
    
    let (mut elapsed, mut cycle, mut fsize) = (0.0f32, 0.0f32, 72u16);
    let mut wave_times: FloatList = schedule_wave();
    let text_start = WAVE_INTERVAL * (WAVES_BEFORE_TEXT as f32);


    loop {
        if is_key_pressed(KeyCode::Escape) {
            break;
        }
        let dt: f32 = get_frame_time().min(0.05);
        let (sw, sh) = (screen_width(), screen_height());

        match state {
            AppState::Waiting => {
                clear_background(Color::new(0.0, 0.0, 0.015, 1.0));
                let tip = "請先啟動錄影，再按 [空白鍵]（3秒後開始施放煙火）";
                let fs = (sw * 0.024).clamp(20.0, 36.0) as u16;
                let dim = measure_text(tip, font.as_ref(), fs, 1.0);
                let a = (get_time() as f32 * 3.0).sin() * 0.25 + 0.65;
                draw_text_ex(
                    tip,
                    (sw - dim.width) * 0.5,
                    sh * 0.5,
                    TextParams {
                        font: font.as_ref(),
                        font_size: fs,
                        color: Color::new(0.85, 0.85, 0.85, a),
                        ..Default::default()
                    },
                );
                if is_key_pressed(KeyCode::Space) {
                    state = AppState::Delaying(0.0);
                    let res = build_slots(&msg, font.as_ref(), sw, sh);
                    slots = res.0;
                    fsize = res.1;
                    clear_background(Color::new(0.0, 0.0, 0.015, 1.0));
                }
                next_frame().await;
                continue;
            }
            AppState::Delaying(ref mut d) => {
                clear_background(Color::new(0.0, 0.0, 0.015, 1.0));
                *d += dt;
                if *d >= START_DELAY {
                    state = AppState::Running;
                }
                next_frame().await;
                continue;
            }
            AppState::Running => {}
        }

        elapsed += dt;
        cycle += dt;

        while let Some(&nt) = wave_times.first() {
            if cycle >= nt {
                wave_times.remove(0);
                rockets.push(Rocket::new_normal(sw, sh));
                audio.play_launch();
            } else {
                break;
            }
        }
        if cycle >= WAVE_INTERVAL {
            cycle -= WAVE_INTERVAL;
            wave_times = schedule_wave();
        }

        if elapsed >= text_start {
            let show_n = ((elapsed - text_start).floor() as usize + 1).min(slots.len());
            for i in 0..show_n {
                if !slots[i].launched {
                    slots[i].launched = true;
                    rockets.push(Rocket::new_text(i, slots[i].center, sw, sh));
                    audio.play_launch();
                }
            }
        }

        draw_rectangle(0.0, 0.0, sw, sh, Color::new(0.0, 0.0, 0.015, 0.17));

        smokes.retain_mut(|s| {
            s.life += dt;
            s.pos += s.vel * dt;
            s.r += 18.0 * dt;
            if s.life < s.max_life {
                let mut c = s.tint;
                let ratio: f32 = 1.0 - s.life / s.max_life;
                c.a = ratio.powi(2) * 0.08;
                draw_circle(s.pos.x, s.pos.y, s.r, c);
                true
            } else {
                false
            }
        });

        rockets.retain_mut(|r| {
            if r.update(dt, sw, sh) {
                draw_trail(&r.trail, r.color, 1.0);
                draw_circle(r.pos.x, r.pos.y, 4.0, WHITE);
                true
            } else {
                trails.push(FadingTrail {
                    trail: std::mem::take(&mut r.trail),
                    color: r.color,
                    timer: 0.0,
                });
                if let Some((idx, target, _, _)) = r.target_char {
                    spawn_explosion(target, true, &mut sparks, &mut flashes, &mut smokes, &audio);
                    if let Some(sl) = slots.get_mut(idx) {
                        sl.revealed = true;
                        sl.timer = 0.0;
                    }
                } else {
                    spawn_explosion(r.pos, false, &mut sparks, &mut flashes, &mut smokes, &audio);
                }
                false
            }
        });

        trails.retain_mut(|ft| {
            ft.timer += dt;
            while ft.timer >= 0.016 && !ft.trail.is_empty() {
                ft.timer -= 0.016;
                ft.trail.remove(0);
            }
            if ft.trail.len() >= 2 {
                draw_trail(
                    &ft.trail,
                    ft.color,
                    (ft.trail.len() as f32 / 75.0).clamp(0.0, 1.0),
                );
                true
            } else {
                false
            }
        });

        flashes.retain_mut(|f| {
            f.life += dt;
            if f.life < f.max_life {
                let p: f32 = f.life / f.max_life;
                let r = f.max_r * (1.0 - (1.0 - p).powi(4));
                let a = (1.0 - p).powf(1.8);
                let mut sg = f.color;
                sg.a = a * 0.22;
                draw_circle(f.pos.x, f.pos.y, r * 2.6, sg);
                draw_circle(
                    f.pos.x,
                    f.pos.y,
                    r * 1.35,
                    Color::new(1.0, 0.0, 0.0, a * 0.45),
                );
                draw_circle(
                    f.pos.x,
                    f.pos.y,
                    r * 0.95,
                    Color::new(1.0, 0.5, 0.0, a * 0.70),
                );
                draw_circle(
                    f.pos.x,
                    f.pos.y,
                    r * 0.55,
                    Color::new(1.0, 1.0, 1.0, a * 0.98),
                );
                true
            } else {
                false
            }
        });

        let mut subs: SparkList = Vec::new();
        sparks.retain_mut(|s| {
            s.life += dt;
            let tx =
                (s.life * 3.5 + s.seed).sin() * 28.0 + (s.life * 8.2 + s.seed * 1.7).cos() * 14.0;
            let ty = (s.life * 4.1 + s.seed).cos() * 12.0;
            s.vel.x += tx * dt;
            s.vel.y += (SPARK_GRAVITY * s.g_mult + ty) * dt;
            s.vel *= s.drag.powf(dt * 60.0);
            s.pos += s.vel * dt;
            s.trail.push(s.pos);
            if s.trail.len() > 22 {
                s.trail.remove(0);
            }

            if s.split && s.life >= s.split_t {
                s.split = false;
                for _ in 0..rand::gen_range(3, 6) {
                    let a = rand::gen_range(0.0f32, TAU);
                    let spd = rand::gen_range(45.0f32, 135.0f32);
                    subs.push(Spark {
                        pos: s.pos,
                        vel: s.vel * 0.4 + vec2(a.cos() * spd, a.sin() * spd),
                        c1: WHITE,
                        c2: s.c1,
                        size: s.size * 0.75,
                        life: 0.0,
                        max_life: (s.max_life - s.life).max(0.6) * rand::gen_range(0.5f32, 0.9f32),
                        drag: 0.955,
                        g_mult: rand::gen_range(0.8f32, 1.4f32),
                        seed: rand::gen_range(0.0f32, TAU),
                        kind: SparkKind::Chrysanthemum,
                        split: false,
                        split_t: 0.0,
                        trail: vec![s.pos],
                        phase: rand::gen_range(0.0f32, TAU),
                    });
                }
            }

            if s.life < s.max_life {
                let p: f32 = s.life / s.max_life;
                let col = if p < 0.08 {
                    let t = p / 0.08;
                    Color::new(
                        1.0 - t + s.c1.r * t,
                        1.0 - t + s.c1.g * t,
                        1.0 - t + s.c1.b * t,
                        1.0,
                    )
                } else {
                    let t = (p - 0.08) / 0.92;
                    Color::new(
                        s.c1.r * (1.0 - t) + s.c2.r * t,
                        s.c1.g * (1.0 - t) + s.c2.g * t,
                        s.c1.b * (1.0 - t) + s.c2.b * t,
                        1.0,
                    )
                };
                let ba = if p < 0.72 {
                    1.0 - p * 0.22
                } else {
                    ((1.0 - p) / 0.28) * 0.84
                };
                let fl = if p > 0.55 {
                    (s.life * 25.0 + s.phase).sin() * 0.35 + 0.65
                } else {
                    (s.life * 14.0 + s.phase).sin() * 0.12 + 0.88
                };
                let alpha = ba * fl;

                if s.trail.len() >= 2 {
                    let tm = match s.kind {
                        SparkKind::Kamuro => 0.90,
                        SparkKind::Chrysanthemum => 0.65,
                        SparkKind::Crackling => 0.55,
                    };
                    for i in 0..(s.trail.len() - 1) {
                        let r = (i + 1) as f32 / s.trail.len() as f32;
                        let mut lc = col;
                        lc.a = alpha * r.powf(1.4) * tm;
                        draw_line(
                            s.trail[i].x,
                            s.trail[i].y,
                            s.trail[i + 1].x,
                            s.trail[i + 1].y,
                            s.size * 0.85 * r,
                            lc,
                        );
                    }
                }
                let mut gl = col;
                gl.a = alpha * 0.24;
                draw_circle(s.pos.x, s.pos.y, s.size * 2.8, gl);
                let mut bd = col;
                bd.a = alpha;
                draw_circle(s.pos.x, s.pos.y, s.size, bd);
                true
            } else {
                false
            }
        });
        sparks.extend(subs);

        for sl in &mut slots {
            if !sl.revealed {
                continue;
            }
            sl.timer += dt;
            let ft = (sl.timer / 0.5).clamp(0.0, 1.0);
            let tc = Color::new(1.0, 1.0 - ft + GOLD.g * ft, 1.0 - ft + GOLD.b * ft, 1.0);
            for (ox, oy) in [
                (-4.0, -4.0),
                (4.0, -4.0),
                (-4.0, 4.0),
                (4.0, 4.0),
                (0.0, 6.0),
            ] {
                draw_text_ex(
                    &sl.text,
                    sl.x + ox,
                    sl.y + oy,
                    TextParams {
                        font: font.as_ref(),
                        font_size: fsize,
                        color: Color::new(0.12, 0.01, 0.0, 0.92),
                        ..Default::default()
                    },
                );
            }
            draw_text_ex(
                &sl.text,
                sl.x,
                sl.y,
                TextParams {
                    font: font.as_ref(),
                    font_size: fsize,
                    color: tc,
                    ..Default::default()
                },
            );
        }

        next_frame().await
    }
}
