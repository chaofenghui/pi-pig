//! Voice-activity detection for hands-free conversation.
//!
//! The robot should let you *just talk*: no button, no chat box. That means
//! something has to decide, from the microphone level alone, when you started
//! speaking and when you finished — then hand the finished utterance to speech
//! recognition.
//!
//! The state machine is deliberately separated from the audio device so it can
//! be unit-tested by feeding it synthetic level traces (see the tests at the
//! bottom of this file). `VoiceLoop` owns no hardware and performs no I/O; the
//! caller samples the mic and drives it.

use std::time::{Duration, Instant};

/// Tuning for [`Vad`].
#[derive(Debug, Clone, Copy)]
pub struct VadConfig {
    /// Level above which we consider the user to be speaking.
    ///
    /// A quiet room measures roughly 0.002-0.010; ordinary speech lands around
    /// 0.05-0.20. 0.022 sits safely above the noise floor of a typical laptop
    /// mic without needing the user to shout.
    pub speech_threshold: f32,
    /// How long the level must stay above the threshold before we commit to
    /// "the user is talking". Stops a cough or a door slam from starting a turn.
    pub onset_hold: Duration,
    /// Silence this long after speech ends the utterance.
    pub silence_hold: Duration,
    /// Hard cap, so a noisy room (or a stuck mic) cannot record forever.
    pub max_utterance: Duration,
    /// Utterances shorter than this are treated as noise and discarded.
    pub min_utterance: Duration,
}

impl Default for VadConfig {
    fn default() -> Self {
        Self {
            speech_threshold: 0.022,
            onset_hold: Duration::from_millis(120),
            silence_hold: Duration::from_millis(900),
            max_utterance: Duration::from_secs(30),
            min_utterance: Duration::from_millis(450),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VadState {
    /// Waiting for the user to start speaking.
    Idle,
    /// Level is above threshold but has not been sustained long enough yet.
    MaybeSpeech,
    /// Recording an utterance.
    Speaking,
}

/// What the caller should do after feeding a level sample.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VadEvent {
    /// Nothing to do.
    None,
    /// Speech just started — begin capturing (the pre-roll should already be
    /// buffered by the recorder).
    StartCapture,
    /// Current utterance grew past `max_utterance`; cut it here.
    ForceCut,
    /// The user finished speaking; this utterance lasted at least
    /// `min_utterance`, so it is worth transcribing.
    UtteranceReady(Duration),
    /// Speech ended but was too short — almost certainly a click or a cough.
    Discarded(Duration),
}

pub struct Vad {
    cfg: VadConfig,
    state: VadState,
    /// When the current candidate/actual speech began.
    speech_started: Option<Instant>,
    /// Last moment the level was above threshold.
    last_loud: Option<Instant>,
    /// When the MaybeSpeech candidate first crossed the threshold.
    candidate_since: Option<Instant>,
}

impl Vad {
    pub fn new(cfg: VadConfig) -> Self {
        Self {
            cfg,
            state: VadState::Idle,
            speech_started: None,
            last_loud: None,
            candidate_since: None,
        }
    }

    /// Current state — used by the tests to assert transitions.
    #[cfg(test)]
    pub fn state(&self) -> VadState {
        self.state
    }

    /// Feed one microphone level sample. `now` is passed in (rather than read
    /// from the clock) so tests can drive time deterministically.
    pub fn feed(&mut self, level: f32, now: Instant) -> VadEvent {
        let loud = level >= self.cfg.speech_threshold;

        if loud {
            self.last_loud = Some(now);
        }

        match self.state {
            VadState::Idle | VadState::MaybeSpeech => {
                if !loud {
                    // Not loud: forget any partial candidate
                    self.candidate_since = None;
                    self.state = VadState::Idle;
                    return VadEvent::None;
                }

                // Loud. Has it been loud long enough to be real speech?
                let since = *self.candidate_since.get_or_insert(now);
                if now.duration_since(since) >= self.cfg.onset_hold {
                    self.state = VadState::Speaking;
                    // The utterance is deemed to have started at the candidate
                    // onset, so a short `onset_hold` does not shorten it.
                    self.speech_started = Some(since);
                    return VadEvent::StartCapture;
                }
                self.state = VadState::MaybeSpeech;
                VadEvent::None
            }

            VadState::Speaking => {
                let started = self.speech_started.unwrap_or(now);
                let elapsed = now.duration_since(started);

                // Hard cap wins over everything else
                if elapsed >= self.cfg.max_utterance {
                    self.reset(now);
                    return VadEvent::ForceCut;
                }

                if loud {
                    return VadEvent::None;
                }

                // Quiet: has it been quiet long enough to call the turn over?
                let last_loud = self.last_loud.unwrap_or(now);
                if now.duration_since(last_loud) >= self.cfg.silence_hold {
                    let duration = last_loud.duration_since(started);
                    self.reset(now);
                    return if duration >= self.cfg.min_utterance {
                        VadEvent::UtteranceReady(duration)
                    } else {
                        VadEvent::Discarded(duration)
                    };
                }
                VadEvent::None
            }
        }
    }

    fn reset(&mut self, _now: Instant) {
        self.state = VadState::Idle;
        self.speech_started = None;
        self.last_loud = None;
        self.candidate_since = None;
    }

    /// Pause detection, e.g. while the robot is speaking so it never transcribes
    /// its own voice coming back through the speakers.
    pub fn reset_for_pause(&mut self, now: Instant) {
        self.reset(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feed a run of identical levels, one sample per 20 ms, advancing the clock.
    fn drive(vad: &mut Vad, start: Instant, ms: u64, level: f32) -> (Instant, Vec<VadEvent>) {
        let mut t = start;
        let mut events = Vec::new();
        let mut elapsed = 0;
        while elapsed < ms {
            t += Duration::from_millis(20);
            elapsed += 20;
            let ev = vad.feed(level, t);
            if ev != VadEvent::None {
                events.push(ev);
            }
        }
        (t, events)
    }

    #[test]
    fn silence_produces_no_events() {
        let mut vad = Vad::new(VadConfig::default());
        let t0 = Instant::now();
        let (_, events) = drive(&mut vad, t0, 5000, 0.001);
        assert!(events.is_empty(), "silence fired events: {:?}", events);
        assert_eq!(vad.state(), VadState::Idle);
    }

    #[test]
    fn steady_speech_starts_capture() {
        let mut vad = Vad::new(VadConfig::default());
        let t0 = Instant::now();
        let (_, events) = drive(&mut vad, t0, 300, 0.10);
        assert_eq!(events, vec![VadEvent::StartCapture]);
        assert_eq!(vad.state(), VadState::Speaking);
    }

    #[test]
    fn brief_blip_is_not_speech() {
        // 60 ms of noise is under onset_hold (120 ms), so it must never start
        let mut vad = Vad::new(VadConfig::default());
        let t0 = Instant::now();
        let (t, events) = drive(&mut vad, t0, 60, 0.10);
        assert!(events.is_empty(), "blip started a turn: {:?}", events);
        // then quiet
        let (_, more) = drive(&mut vad, t, 500, 0.001);
        assert!(more.is_empty());
        assert_eq!(vad.state(), VadState::Idle);
    }

    #[test]
    fn full_utterance_is_ready_after_silence() {
        let mut vad = Vad::new(VadConfig::default());
        let t0 = Instant::now();
        // Speak for 1.5 s
        let (t, ev1) = drive(&mut vad, t0, 1500, 0.10);
        assert_eq!(ev1, vec![VadEvent::StartCapture]);

        // Then go quiet for longer than silence_hold (900 ms)
        let (_, ev2) = drive(&mut vad, t, 1000, 0.001);
        assert_eq!(ev2.len(), 1, "expected one finish event, got {:?}", ev2);
        match ev2[0] {
            VadEvent::UtteranceReady(d) => {
                // ~1.5 s of speech, minus nothing: onset counted from first loud sample
                assert!(
                    d >= Duration::from_millis(1400) && d <= Duration::from_millis(1600),
                    "unexpected duration {:?}",
                    d
                );
            }
            other => panic!("expected UtteranceReady, got {:?}", other),
        }
        assert_eq!(vad.state(), VadState::Idle);
    }

    #[test]
    fn too_short_utterance_is_discarded() {
        let mut vad = Vad::new(VadConfig::default());
        let t0 = Instant::now();
        // 200 ms: above onset_hold (120 ms) but below min_utterance (450 ms)
        let (t, ev1) = drive(&mut vad, t0, 200, 0.10);
        assert_eq!(ev1, vec![VadEvent::StartCapture]);
        let (_, ev2) = drive(&mut vad, t, 1000, 0.001);
        assert_eq!(ev2.len(), 1, "got {:?}", ev2);
        assert!(
            matches!(ev2[0], VadEvent::Discarded(_)),
            "expected Discarded, got {:?}",
            ev2[0]
        );
    }

    #[test]
    fn pauses_inside_speech_do_not_end_the_turn() {
        let mut vad = Vad::new(VadConfig::default());
        let t0 = Instant::now();
        let (t1, _) = drive(&mut vad, t0, 500, 0.10);
        // A short pause (well under silence_hold of 900 ms)
        let (t2, quiet) = drive(&mut vad, t1, 300, 0.001);
        assert!(quiet.is_empty(), "short pause ended the turn: {:?}", quiet);
        assert_eq!(vad.state(), VadState::Speaking);
        // Resume speaking
        let (t3, resume) = drive(&mut vad, t2, 500, 0.10);
        assert!(resume.is_empty(), "resume fired unexpected event: {:?}", resume);
        // Now a real pause ends it
        let (_, done) = drive(&mut vad, t3, 1000, 0.001);
        assert_eq!(done.len(), 1);
        assert!(matches!(done[0], VadEvent::UtteranceReady(_)));
    }

    #[test]
    fn max_utterance_forces_a_cut() {
        let mut cfg = VadConfig::default();
        cfg.max_utterance = Duration::from_millis(1000);
        cfg.silence_hold = Duration::from_secs(10); // never ends on silence
        let mut vad = Vad::new(cfg);
        let t0 = Instant::now();
        let (_, events) = drive(&mut vad, t0, 1500, 0.10);
        assert!(
            events.contains(&VadEvent::ForceCut),
            "no force cut in {:?}",
            events
        );
        // The remaining loud audio legitimately starts a NEW turn after the cut,
        // so the state need not be Idle here — only that a cut happened.
    }

    #[test]
    fn recovers_for_a_second_turn() {
        let mut vad = Vad::new(VadConfig::default());
        let t0 = Instant::now();
        let (t1, _) = drive(&mut vad, t0, 800, 0.10);
        let (t2, _) = drive(&mut vad, t1, 1000, 0.001);
        // The second utterance needs to exceed min_utterance (450 ms) to survive,
        // so speak for 800 ms just like the first.
        let (t3, ev) = drive(&mut vad, t2, 800, 0.10);
        assert_eq!(ev, vec![VadEvent::StartCapture], "second turn failed to start");
        let (_, ev2) = drive(&mut vad, t3, 1000, 0.001);
        assert!(
            matches!(ev2.first(), Some(VadEvent::UtteranceReady(_))),
            "second turn failed to finish: {:?}",
            ev2
        );
    }

    #[test]
    fn threshold_boundary_is_inclusive() {
        let mut cfg = VadConfig::default();
        cfg.speech_threshold = 0.05;
        let mut vad = Vad::new(cfg);
        let t0 = Instant::now();
        // Exactly at threshold counts as speech
        let (_, events) = drive(&mut vad, t0, 300, 0.05);
        assert_eq!(events, vec![VadEvent::StartCapture]);
    }

    #[test]
    fn just_below_threshold_is_silence() {
        let mut cfg = VadConfig::default();
        cfg.speech_threshold = 0.05;
        let mut vad = Vad::new(cfg);
        let t0 = Instant::now();
        let (_, events) = drive(&mut vad, t0, 2000, 0.049);
        assert!(events.is_empty(), "sub-threshold noise triggered: {:?}", events);
    }

    #[test]
    fn pause_for_tts_resets_cleanly() {
        let mut vad = Vad::new(VadConfig::default());
        let t0 = Instant::now();
        let (t1, _) = drive(&mut vad, t0, 300, 0.10);
        assert_eq!(vad.state(), VadState::Speaking);

        vad.reset_for_pause(t1);
        assert_eq!(vad.state(), VadState::Idle);

        // After the pause, a fresh utterance works normally
        let (_, ev) = drive(&mut vad, t1, 300, 0.10);
        assert_eq!(ev, vec![VadEvent::StartCapture]);
    }

    #[test]
    fn onset_hold_is_respected_exactly() {
        // Below onset_hold -> no start; at onset_hold -> start
        let mut cfg = VadConfig::default();
        cfg.onset_hold = Duration::from_millis(200);

        let mut vad = Vad::new(cfg);
        let t0 = Instant::now();
        let (t, ev) = drive(&mut vad, t0, 180, 0.10);
        assert!(ev.is_empty(), "started before onset_hold: {:?}", ev);
        let (_, ev2) = drive(&mut vad, t, 40, 0.10);
        assert_eq!(ev2, vec![VadEvent::StartCapture]);
    }
}