use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub mod accessory;
pub mod knowledge;
pub mod memory;
pub mod mistakes;
pub mod profiles;
pub mod progress;
pub mod router;
pub use accessory::{aura_for_level, worn_for_level};
pub use knowledge::KnowledgeBase;
pub use memory::CompanionMemory;
pub use profiles::ProfileBook;
pub use mistakes::{grade, Exercise, MistakeBook};
pub use progress::{LearnActivity, Progress};
pub use router::{classify, story_prompt, Intent, WordBook};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PigMood {
    Idle,
    Happy,
    Thinking,
    Talking,
}

/// A single drawn posture of the sprite
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pose {
    Normal,
    Blink,
    TiltL,
    TiltR,
    Squash,
}

pub struct Pig {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub dragging: bool,
    pub drag_offset_x: i32,
    pub drag_offset_y: i32,
    pub auto_move: bool,
    pub facing_right: bool,
    pub mood: PigMood,
    pub chat_bubble_visible: bool,
    pub chat_message: String,
    /// vertical bounce offset applied at draw time (feet stay planted)
    pub bob: i32,
    /// eased sub-pixel bounce for smooth motion (Android renders this)
    pub bob_f: f32,
    /// eased horizontal position for smooth wandering
    pub x_f: f32,
    /// True while the mouse cursor is over the pig. Freezes movement so a user
    /// can actually hit a moving target with the right-click menu.
    pub paused_by_hover: bool,

    aspect: f32,
    velocity: f64,
    /// eased velocity actually applied (ramps toward `velocity`)
    vel_smooth: f64,
    x_accum: f64,
    walking: bool,
    pose: Pose,
    next_pose_at: Instant,
    next_move_at: Instant,
    mood_until: Option<Instant>,
    bubble_until: Option<Instant>,
    last_tick: Instant,
    bob_target: f32,
    anim_t: f32,
}

impl Pig {
    pub fn new(screen_w: i32, screen_h: i32, height: i32, aspect: f32) -> Self {
        let width = (height as f32 * aspect) as i32;
        let floor = screen_h - height - 48;
        Self {
            x: (screen_w - width) / 2,
            y: floor,
            width,
            height,
            dragging: false,
            drag_offset_x: 0,
            drag_offset_y: 0,
            auto_move: true,
            facing_right: true,
            mood: PigMood::Idle,
            chat_bubble_visible: false,
            chat_message: String::new(),
            bob: 0,
            bob_f: 0.0,
            x_f: ((screen_w - width) / 2) as f32,
            paused_by_hover: false,
            aspect,
            velocity: 1.6,
            vel_smooth: 0.0,
            x_accum: ((screen_w - width) / 2) as f64,
            walking: true,
            pose: Pose::Normal,
            next_pose_at: Instant::now() + Duration::from_millis(300),
            next_move_at: Instant::now() + Duration::from_secs(fastrand::u64(3..7)),
            mood_until: None,
            bubble_until: None,
            last_tick: Instant::now(),
            bob_target: 0.0,
            anim_t: 0.0,
        }
    }

    /// A pig at an explicit rect, not wandering — for the accessory render tests,
    /// which need a deterministic position and pose.
    pub fn for_test(x: i32, y: i32, width: i32, height: i32) -> Self {
        let mut p = Pig::new(1920, 1080, height, width as f32 / height as f32);
        p.x = x;
        p.y = y;
        p.width = width;
        p.height = height;
        p.bob = 0;
        p.bob_f = 0.0;
        p.auto_move = false;
        p.pose = Pose::Normal;
        p
    }

    /// Force a specific pose — used by the accessory render tests, which need to
    /// check that each pose's face anchor is applied.
    pub fn set_pose_for_test(&mut self, pose: Pose) {
        self.pose = pose;
    }

    pub fn set_size(&mut self, height: i32) {
        self.height = height;
        self.width = (height as f32 * self.aspect) as i32;
    }

    /// Smoothly chase a target with an exponential ease (frame-rate independent).
    fn ease(cur: f32, target: f32, dt: f32, rate: f32) -> f32 {
        cur + (target - cur) * (1.0 - (-rate * dt).exp())
    }

    pub fn show_bubble(&mut self, msg: String) {
        self.chat_message = msg;
        self.chat_bubble_visible = true;
        self.bubble_until = Some(Instant::now() + Duration::from_secs(14));
        if self.mood == PigMood::Idle {
            self.mood = PigMood::Talking;
        }
    }

    /// Short happy hop (after a reply lands)
    pub fn celebrate(&mut self) {
        self.mood = PigMood::Happy;
        self.mood_until = Some(Instant::now() + Duration::from_millis(1400));
    }

    pub fn tick(&mut self, screen_w: i32, screen_h: i32) {
        let now = Instant::now();
        let dt = (now - self.last_tick).as_secs_f32().clamp(0.0, 0.1);
        self.last_tick = now;
        self.anim_t += dt;

        // expire transient moods / the chat bubble
        if let Some(t) = self.mood_until {
            if now >= t {
                self.mood_until = None;
                if self.mood == PigMood::Happy {
                    self.mood = if self.chat_bubble_visible {
                        PigMood::Talking
                    } else {
                        PigMood::Idle
                    };
                }
            }
        }
        if let Some(t) = self.bubble_until {
            if now >= t {
                self.bubble_until = None;
                self.chat_bubble_visible = false;
                self.chat_message.clear();
                if self.mood == PigMood::Talking {
                    self.mood = PigMood::Idle;
                }
            }
        }

        // ── locomotion: wander, pause, turn around ──
        // `paused_by_hover` freezes movement while the cursor is over the pig so a
        // right-click can actually land on it; a moving target is unclickable.
        if self.auto_move && !self.dragging && !self.paused_by_hover {
            if now >= self.next_move_at {
                if self.walking {
                    self.walking = false;
                    self.next_move_at = now + Duration::from_secs(fastrand::u64(2..6));
                } else {
                    self.walking = true;
                    let speed = 1.2 + fastrand::f64() * 1.2;
                    self.velocity = if fastrand::bool() { speed } else { -speed };
                    self.facing_right = self.velocity > 0.0;
                    self.next_move_at = now + Duration::from_secs(fastrand::u64(2..6));
                }
            }
            // ease velocity toward target (soft start/stop, no jerky reversals)
            let target = if self.walking { self.velocity } else { 0.0 };
            self.vel_smooth += (target - self.vel_smooth) * (1.0 - (-6.0 * dt as f64).exp());
            self.x_accum += self.vel_smooth * dt as f64 * 60.0;
            if self.x_accum < 0.0 {
                self.x_accum = 0.0;
                self.velocity = self.velocity.abs();
                self.facing_right = true;
            }
            if self.x_accum + self.width as f64 > screen_w as f64 {
                self.x_accum = screen_w as f64 - self.width as f64;
                self.velocity = -self.velocity.abs();
                self.facing_right = false;
            }
            self.x = self.x_accum.round() as i32;
            self.x_f = self.x_accum as f32;
        } else {
            self.x_accum = self.x as f64;
            self.x_f = self.x as f32;
            self.vel_smooth = 0.0;
        }

        // feet stay on the floor line unless being dragged
        let floor = screen_h - self.height - 48;
        self.y = if self.dragging {
            self.y.clamp(0, screen_h - self.height)
        } else {
            floor
        };

        // ── pose state machine ──
        if now >= self.next_pose_at {
            match self.mood {
                PigMood::Happy => {
                    // excited little hops
                    self.pose = if self.pose == Pose::Squash { Pose::Normal } else { Pose::Squash };
                    self.bob_target = if self.pose == Pose::Normal { -8.0 } else { 0.0 };
                    self.next_pose_at = now + Duration::from_millis(180);
                }
                PigMood::Talking => {
                    // gentle bounce while speaking
                    self.pose = if self.pose == Pose::Squash { Pose::Normal } else { Pose::Squash };
                    self.bob_target = if self.pose == Pose::Normal { -3.5 } else { 0.0 };
                    self.next_pose_at = now + Duration::from_millis(340);
                }
                PigMood::Thinking => {
                    // head tilt + occasional blink
                    self.pose = if self.pose == Pose::Blink {
                        Pose::TiltL
                    } else if fastrand::u32(0..8) == 0 {
                        Pose::Blink
                    } else {
                        Pose::TiltL
                    };
                    self.bob_target = 0.0;
                    self.next_pose_at = now + Duration::from_millis(220);
                }
                PigMood::Idle => {
                    if self.walking && self.auto_move && !self.dragging {
                        // waddle: rock side to side while stepping
                        self.pose = if self.pose == Pose::TiltL { Pose::TiltR } else { Pose::TiltL };
                        self.bob_target = if self.pose == Pose::TiltL { -2.5 } else { 0.0 };
                        self.next_pose_at = now + Duration::from_millis(200);
                    } else {
                        // standing: mostly still, blink now and then, rare tilt
                        self.pose = match self.pose {
                            Pose::Blink | Pose::TiltL | Pose::TiltR => Pose::Normal,
                            Pose::Normal | Pose::Squash => {
                                let r = fastrand::u32(0..100);
                                if r < 7 {
                                    Pose::Blink
                                } else if r < 11 {
                                    if fastrand::bool() { Pose::TiltL } else { Pose::TiltR }
                                } else {
                                    Pose::Normal
                                }
                            }
                        };
                        self.bob_target = 0.0;
                        self.next_pose_at = now
                            + Duration::from_millis(if self.pose == Pose::Normal {
                                fastrand::u64(700..2600)
                            } else {
                                260
                            });
                    }
                }
            }
        }

        // ── smooth breathing + eased bob (kills the stiff frame-snapping) ──
        let breathe = if self.walking { 0.0 } else { (self.anim_t * 2.2).sin() * 1.2 };
        self.bob_f = Self::ease(self.bob_f, self.bob_target + breathe, dt, 14.0);
        self.bob = self.bob_f.round() as i32;
    }

    /// Which embedded sprite frame to draw right now
    pub fn frame_name(&self) -> &'static str {
        let base = match self.pose {
            Pose::Normal => "idle",
            Pose::Blink => "blink",
            Pose::TiltL => "tilt_l",
            Pose::TiltR => "tilt_r",
            Pose::Squash => "squash",
        };
        if self.facing_right {
            base
        } else {
            match base {
                "idle" => "idle_flip",
                "blink" => "blink_flip",
                "tilt_l" => "tilt_l_flip",
                "tilt_r" => "tilt_r_flip",
                _ => "squash_flip",
            }
        }
    }
}

pub type SharedPig = Arc<Mutex<Pig>>;
