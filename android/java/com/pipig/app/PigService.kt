package com.pipig.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Intent
import android.graphics.PixelFormat
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.speech.RecognitionListener
import android.speech.RecognizerIntent
import android.speech.SpeechRecognizer
import android.view.Choreographer
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.TextView
import java.nio.ByteBuffer
import kotlin.math.abs

/**
 * The pig lives here: a full-screen transparent overlay (TYPE_APPLICATION_OVERLAY)
 * that is NOT touchable except on the pig itself — touches elsewhere fall through
 * to the launcher, so the phone stays fully usable while the pig wanders.
 *
 * Voice loop: tap pig → SpeechRecognizer (on-device when available) → Rust LLM
 * call on a worker thread → TTS speaks the reply → bubble shows it. Double-tap
 * toggles continuous mode (re-arms the recognizer after each turn).
 */
class PigService : Service(), Choreographer.FrameCallback {
    private lateinit var wm: WindowManager
    private lateinit var overlay: FrameLayout
    private lateinit var pigView: ImageView
    private lateinit var bubble: TextView
    private lateinit var params: WindowManager.LayoutParams
    private val handler = Handler(Looper.getMainLooper())
    private var recognizer: SpeechRecognizer? = null
    private var listening = false
    private var continuous = false
    private var busy = false
    private var screenW = 1080
    private var screenH = 2400
    private var frameBuf: ByteBuffer? = null
    private var bitmap: android.graphics.Bitmap? = null
    // ONE bitmap, bound to the ImageView once. Pixels are rewritten in place
    // each frame and the view is invalidated — no drawable churn, no flicker.
    // (The old front/back swap rebound a different Bitmap every frame, which
    // reallocates the BitmapDrawable 60×/s and forces relayout each time.)
    private var bitmapBound = false
    // TTS playback state — continuous mode must not re-open the mic while the
    // pig is still speaking, or it records its own voice
    @Volatile private var ttsSpeaking = false
    private var lastWindowX = Int.MIN_VALUE
    private var lastWindowY = Int.MIN_VALUE
    private var lastWindowUpdate = 0L
    private var bubbleHeadroom = 300
    // short rolling context for the on-device model (role to content)
    private val history = ArrayDeque<Pair<String, String>>()
    // MagicVoice never fires ERROR_SPEECH_TIMEOUT on silence — watchdog it ourselves
    private var speechStarted = false
    private val listenWatchdog = Runnable {
        if (listening) {
            android.util.Log.i("PiPig", "watchdog: no speech, cancelling")
            recognizer?.cancel()
            listening = false
            PigNative.setMood(0)
            showBubble("😶 没听到声音，再点我说话")
        }
    }

    // drag state
    private var downX = 0f
    private var downY = 0f
    private var dragging = false
    private var lastTap = 0L

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_GRADE_PHOTO) {
            val path = intent.getStringExtra(EXTRA_IMAGE_PATH)
            if (!path.isNullOrEmpty()) {
                gradePhoto(java.io.File(path))
            }
        }
        if (intent?.action == ACTION_STUDY_NUDGE) {
            // reminder tap → tonight's story, one tap from the notification
            if (!busy && !listening) {
                busy = true
                PigNative.setMood(2)
                Thread {
                    val reply = dailyStory()
                    handler.post { finishTurn(reply) }
                }.start()
            }
        }
        if (intent?.action == ACTION_SHOW_PROGRESS) {
            showBubble(PigNative.progressCard())
            VoiceBox.speak(PigNative.progressCard())
        }
        if (intent?.action == ACTION_ENROLL_VOICE) {
            val name = intent.getStringExtra(EXTRA_CHILD_NAME) ?: ""
            if (name.isNotEmpty()) startEnrollment(name)
        }
        // OEMs drop alarms; re-arm on every service start (idempotent)
        StudyReminder.sync(this)
        // weekly learning report (local stats, throttled to 7 days)
        Thread { WeeklyReport.check(this) }.start()
        return START_STICKY
    }

    // ── photo homework grading ──
    private fun gradePhoto(image: java.io.File) {
        if (busy) {
            showBubble("⏳ 正在忙，等一下再拍哦")
            return
        }
        busy = true
        PigNative.setMood(2)
        showBubble("📷 收到作业照片，让我看看…")
        VisionBrain.start(this)
        Thread {
            // wait for the vision model (first use downloads ~2GB)
            val deadline = System.currentTimeMillis() + 30 * 60_000L
            while (!VisionBrain.ready && System.currentTimeMillis() < deadline) {
                if (VisionBrain.state == "failed") break
                val st = VisionBrain.statusLine()
                if (st.isNotEmpty()) handler.post { showBubble(st) }
                Thread.sleep(1500)
            }
            if (!VisionBrain.ready) {
                handler.post { finishTurn("ERR:视觉模型没准备好，稍后再拍一次试试") }
                return@Thread
            }
            handler.post { showBubble("🔍 正在逐题批改…") }
            val t0 = System.currentTimeMillis()
            val raw = VisionBrain.grade(image.absolutePath)
            android.util.Log.i("PiPig", "photo grade ${System.currentTimeMillis() - t0}ms: $raw")
            // free the NPU for the audio/text brains
            VisionBrain.release()
            if (raw.startsWith("ERR:")) {
                handler.post { finishTurn(raw) }
                return@Thread
            }
            val (reply, wrongCount) = parsePhotoGrading(raw)
            val celebrate = awardCelebration("photo")
            handler.post {
                finishTurn(reply + celebrate)
                if (wrongCount > 0) {
                    handler.postDelayed({ showBubble("📝 ${wrongCount}道错题已进错题本，说「复习错题」重做！") }, 4000)
                }
            }
        }.start()
    }

    /** Parse "题目|学科|学生答案|正确答案|对/错" lines; record wrong ones. */
    private fun parsePhotoGrading(raw: String): Pair<String, Int> {
        var total = 0
        var wrong = 0
        val details = StringBuilder()
        for (line in raw.lines()) {
            val p = line.split("|").map { it.trim() }
            if (p.size < 5) continue
            val (q, subj, mine, correct, verdict) = listOf(p[0], p[1], p[2], p[3], p[4])
            if (q.isEmpty() || q == "看不清") continue
            total++
            val isWrong = verdict.contains("错")
            if (isWrong) {
                wrong++
                PigNative.recordPhotoMistake(subj, q, mine, correct)
                details.append("\n❌ $q：你写 $mine，应为 $correct")
            }
        }
        if (total == 0) {
            return "📷 照片里的题没看清，换个光线再拍一张？" to 0
        }
        val head = if (wrong == 0) {
            "🎉 全对！${total}道题都做得棒棒的！"
        } else {
            "📷 批改完啦：${total}道题，对${total - wrong}道，错${wrong}道。"
        }
        return (head + details.toString()) to wrong
    }

    override fun onCreate() {
        super.onCreate()
        startInForeground()

        PigNative.initLog()
        PigNative.loadAssets(this)
        // Knowledge base: external files (auto-updated) override built-in data
        PigNative.reloadKnowledge(KnowledgeUpdater.dir(this).absolutePath)
        KnowledgeUpdater.checkAsync(this)
        // app self-update: pull new APKs from GitHub Releases (throttled 1/day)
        AppUpdater.checkAsync(this)
        // Voiceprint model (CPU, bundled asset) — load off the main thread
        Thread { VoicePrint.init(this) }.start()

        val dm = resources.displayMetrics
        screenW = dm.widthPixels
        screenH = dm.heightPixels
        val pigH = (dm.density * 110).toInt() // ~110dp tall pig
        PigNative.init(screenW, screenH, pigH)

        wm = getSystemService(WINDOW_SERVICE) as WindowManager
        buildOverlay()

        // Rotation / split-screen / fold: displayMetrics change under us.
        // Re-init the pig's world and reposition the overlay window, or the
        // pig wanders off-screen with stale coordinates.
        registerComponentCallbacks(object : android.content.ComponentCallbacks {
            override fun onConfigurationChanged(newConfig: android.content.res.Configuration) {
                handler.post {
                    val m = resources.displayMetrics
                    if (m.widthPixels != screenW || m.heightPixels != screenH) {
                        screenW = m.widthPixels
                        screenH = m.heightPixels
                        PigNative.init(screenW, screenH, (m.density * 110).toInt())
                        params.width = PigNative.pigW()
                        params.height = PigNative.pigH() + bubbleHeadroom
                        params.x = PigNative.pigX()
                        params.y = PigNative.pigY() - bubbleHeadroom
                        lastWindowX = Int.MIN_VALUE; lastWindowY = Int.MIN_VALUE
                        try { wm.updateViewLayout(overlay, params) } catch (_: Exception) {}
                        android.util.Log.i("PiPig", "screen changed: ${screenW}x${screenH}")
                    }
                }
            }
            override fun onLowMemory() {
                // release the lazily-loaded vision model first — it's the
                // biggest optional resident
                VisionBrain.release()
            }
        })

        // VoiceBox owns TTS from now on: streaming sentence-by-sentence,
        // selectable voices. The service only tracks "is speaking" for the
        // continuous-mode re-arm logic.
        VoiceBox.init(this) {
            handler.postDelayed({
                ttsSpeaking = VoiceBox.isSpeaking
                maybeRearm()
            }, 50)
        }
        // poll speaking state: VoiceBox callbacks are per-utterance; a light
        // poll keeps continuous mode in sync without a callback web
        handler.post(object : Runnable {
            override fun run() {
                val s = VoiceBox.isSpeaking
                if (s != ttsSpeaking) {
                    ttsSpeaking = s
                    if (!s) maybeRearm()
                }
                handler.postDelayed(this, 250)
            }
        })

        // On-device brains (GenieX / Hexagon NPU). Download once, then offline.
        // AudioBrain (Gemma) hears speech directly; LocalBrain (Qwen) is text fallback.
        AudioBrain.start(this)
        LocalBrain.start(this)

        Choreographer.getInstance().postFrameCallback(this)
        handler.postDelayed({ showBubble("👋 点我说话，双击持续对话") }, 1200)
    }

    private fun startInForeground() {
        val channelId = "pipig"
        if (Build.VERSION.SDK_INT >= 26) {
            val nm = getSystemService(NOTIFICATION_SERVICE) as NotificationManager
            nm.createNotificationChannel(NotificationChannel(channelId, "Pi Pig", NotificationManager.IMPORTANCE_LOW))
            val n: Notification = Notification.Builder(this, channelId)
                .setContentTitle("🐷 Pi Pig 在桌面上")
                .setContentText("点小猪说话 · 双击持续对话")
                .setSmallIcon(android.R.drawable.ic_menu_compass)
                .build()
            startForeground(1, n)
        }
    }

    private fun buildOverlay() {
        overlay = FrameLayout(this)
        pigView = ImageView(this)
        val d = resources.displayMetrics.density
        bubble = TextView(this).apply {
            visibility = View.GONE
            textSize = 13f
            setTextColor(0xFF4A3B40.toInt())
            // rounded bubble instead of a hard white rectangle
            background = android.graphics.drawable.GradientDrawable().apply {
                setColor(0xF7FFFFFF.toInt())
                cornerRadius = 14f * d
                setStroke((1.5f * d).toInt(), 0x33E8A0B0)
            }
            setPadding((14 * d).toInt(), (9 * d).toInt(), (14 * d).toInt(), (9 * d).toInt())
            maxWidth = (260 * d).toInt()
            // no elevation: it forces an extra outline/shadow layer on every
            // window recomposite — one more thing that can flash on MagicOS
        }
        overlay.addView(bubble)
        overlay.addView(pigView)

        val type = if (Build.VERSION.SDK_INT >= 26)
            WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY
        else @Suppress("DEPRECATION") WindowManager.LayoutParams.TYPE_PHONE

        params = WindowManager.LayoutParams(
            WindowManager.LayoutParams.MATCH_PARENT,
            WindowManager.LayoutParams.MATCH_PARENT,
            type,
            // NOT_FOCUSABLE + NOT_TOUCHABLE would block the pig too; instead we
            // keep the window touchable but return false from touch handling
            // outside the pig — with FLAG_NOT_TOUCH_MODAL the rest falls through.
            WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE or
                WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL or
                WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN,
            PixelFormat.TRANSLUCENT
        )
        params.gravity = Gravity.TOP or Gravity.START

        // Tiny window sized to the pig + bubble headroom, moved as the pig walks.
        // Touches outside it never reach us.
        //
        // FLICKER FIX: the window geometry must NOT depend on the bubble's
        // visibility. The window always reserves the headroom above the pig and
        // its top-left is fixed relative to the pig; only the bubble's own
        // layout inside the window changes. Previously every bubble show/hide
        // resized/moved the window (a binder IPC + full recomposite), which on
        // MagicOS made the whole overlay flash.
        bubbleHeadroom = (150 * resources.displayMetrics.density).toInt()
        params.width = PigNative.pigW()
        params.height = PigNative.pigH() + bubbleHeadroom
        params.x = PigNative.pigX()
        params.y = PigNative.pigY() - bubbleHeadroom

        pigView.setOnTouchListener { _, ev -> onTouchPig(ev) }
        wm.addView(overlay, params)
    }

    private fun bubbleMaxWidth(): Int = (260 * resources.displayMetrics.density).toInt()

    private fun onTouchPig(ev: MotionEvent): Boolean {
        when (ev.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                downX = ev.rawX; downY = ev.rawY; dragging = false
            }
            MotionEvent.ACTION_MOVE -> {
                val dx = ev.rawX - downX
                val dy = ev.rawY - downY
                if (dragging || abs(dx) > 24 || abs(dy) > 24) {
                    dragging = true
                    PigNative.dragTo((ev.rawX - PigNative.pigW() / 2).toInt(), (ev.rawY - PigNative.pigH() / 2).toInt())
                }
            }
            MotionEvent.ACTION_UP -> {
                if (dragging) {
                    PigNative.dragEnd()
                } else {
                    val now = System.currentTimeMillis()
                    if (now - lastTap < 350) {
                        continuous = !continuous
                        showBubble(if (continuous) "🎧 持续对话开 — 直接说话" else "🔇 持续对话关")
                        if (continuous && !listening && !busy && !ttsSpeaking) startListening()
                    } else {
                        val prefs = getSharedPreferences("pipig", MODE_PRIVATE)
                        val hasCloud = SecurePrefs.apiKey(this).isNotEmpty()
                        if (!AudioBrain.ready && !LocalBrain.ready && !hasCloud) {
                            val st = AudioBrain.statusLine().ifEmpty { LocalBrain.statusLine() }
                            showBubble(st.ifEmpty { "⏳ 端侧大脑启动中…" })
                        } else if (listening) stopListening() else startListening()
                    }
                    android.util.Log.i("PiPig", "tap: listening=$listening busy=$busy continuous=$continuous brain=${LocalBrain.state}")
                    lastTap = now
                }
            }
        }
        return true
    }

    // ── animation ──
    override fun doFrame(frameTimeNanos: Long) {
        val rgba = PigNative.tick()
        val w = PigNative.pigW()
        val h = PigNative.pigH()
        if (rgba.isNotEmpty() && w > 0 && h > 0) {
            // Single stable bitmap: copy the new frame into it, then invalidate.
            // The ImageView keeps the same drawable forever — the GPU surface
            // never sees a torn or half-updated frame because copyPixelsFromBuffer
            // completes before invalidate() schedules the next draw.
            val bmp = bitmap?.takeIf { it.width == w && it.height == h }
                ?: android.graphics.Bitmap.createBitmap(w, h, android.graphics.Bitmap.Config.ARGB_8888).also {
                    bitmap = it
                    bitmapBound = false
                }
            val buf = frameBuf?.takeIf { it.capacity() == rgba.size } ?: ByteBuffer.allocate(rgba.size).also { frameBuf = it }
            buf.clear(); buf.put(rgba); buf.rewind()
            bmp.copyPixelsFromBuffer(buf)
            if (!bitmapBound) {
                pigView.setImageBitmap(bmp)
                bitmapBound = true
            } else {
                pigView.invalidate()
            }
            // The pig ALWAYS sits at y = bubbleHeadroom inside the window; the
            // window itself is positioned at pigY - bubbleHeadroom. This offset
            // is constant — it must never depend on bubble visibility.
            pigView.layout(0, bubbleHeadroom, w, bubbleHeadroom + h)
        }
        // Bubble: measure only when visible; grow the window width if a long
        // reply needs more room, but never move the window's top-left because
        // of the bubble — that is what made the pig flash on every message.
        val bubbleVisible = bubble.visibility == View.VISIBLE
        var bw = 0; var bh = 0
        if (bubbleVisible) {
            bubble.measure(
                View.MeasureSpec.makeMeasureSpec(bubbleMaxWidth(), View.MeasureSpec.AT_MOST),
                View.MeasureSpec.makeMeasureSpec(bubbleHeadroom, View.MeasureSpec.AT_MOST)
            )
            bw = bubble.measuredWidth.coerceAtLeast(1)
            bh = bubble.measuredHeight.coerceAtLeast(1)
            bubble.layout(0, bubbleHeadroom - bh - 6, bw, bubbleHeadroom - 6)
        }
        // Move the window with the pig — THROTTLE to ~20fps and only when the
        // position actually changed by >=2px. Width grows only while a wide
        // bubble is visible (the pig stays anchored at x=0, so it never jumps);
        // bubble show/hide never changes the window's position or height.
        val nx = PigNative.pigX()
        val ny = PigNative.pigY() - bubbleHeadroom
        val nw = maxOf(w, if (bubbleVisible) bw else 0)
        val now = android.os.SystemClock.uptimeMillis()
        val moved = abs(nx - lastWindowX) >= 2 || abs(ny - lastWindowY) >= 2
        val resized = nw != params.width
        if ((moved || resized) && now - lastWindowUpdate >= 50) {
            lastWindowX = nx; lastWindowY = ny; lastWindowUpdate = now
            params.x = nx; params.y = ny
            params.width = nw
            try { wm.updateViewLayout(overlay, params) } catch (_: Exception) {}
        }
        Choreographer.getInstance().postFrameCallback(this)
    }

    // ── voice ──
    // Primary path: record PCM ourselves → Gemma audio model on NPU hears it.
    // MagicVoice's RecognitionService records but never returns results to
    // third-party apps, so we bypass it entirely when AudioBrain is ready.
    private var mic: MicRecorder? = null

    private fun startListening() {
        if (listening || busy || ttsSpeaking) return
        if (AudioBrain.ready) {
            startMicListening()
            return
        }
        // fallback: system recognizer (works on non-MagicOS devices)
        val r = ensureRecognizer() ?: return
        val intent = Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
            putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
            putExtra(RecognizerIntent.EXTRA_LANGUAGE, "zh-CN")
            putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, false)
            putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
            if (Build.VERSION.SDK_INT >= 23) putExtra(RecognizerIntent.EXTRA_PREFER_OFFLINE, true)
        }
        listening = true
        speechStarted = false
        PigNative.setMood(3)
        showBubble("👂 我在听…")
        handler.removeCallbacks(listenWatchdog)
        handler.postDelayed(listenWatchdog, 8000)
        r.startListening(intent)
    }

    private fun startMicListening() {
        listening = true
        PigNative.setMood(3)
        showBubble("👂 我在听…说完停一下")
        val wav = java.io.File(cacheDir, "utterance.wav")
        val m = MicRecorder(wav)
        mic = m
        m.start { file ->
            handler.post {
                listening = false
                mic = null
                if (file == null) {
                    PigNative.setMood(0)
                    showBubble("😶 没听到声音，再点我说话")
                    if (continuous) handler.postDelayed({ if (continuous && !busy && !ttsSpeaking) startListening() }, 800)
                } else {
                    handleAudio(file)
                }
            }
        }
    }

    private fun handleAudio(wav: java.io.File) {
        busy = true
        PigNative.setMood(2)
        showBubble("👂 听到了，让我想想…")
        Thread {
            // stage 0: voiceprint identification — switch to the speaking child
            // before any per-child state is touched. CPU ~100ms, runs alongside.
            val speaker = VoicePrint.identify(wav)
            if (speaker.isNotEmpty()) {
                val cur = PigNative.activeName()
                if (speaker != cur) {
                    val r = PigNative.switchProfile(speaker)
                    if (r.isNotEmpty()) {
                        history.clear()
                        pendingQuiz = null
                        pendingExercise = null
                        handler.post { showBubble("🎙 听出来是${speaker}啦！") }
                        android.util.Log.i("PiPig", "voiceprint switched to $speaker")
                    }
                }
            }
            val t0 = System.currentTimeMillis()
            // stage 1: fast transcription only (short output = low latency)
            val transcript = AudioBrain.transcribe(wav.absolutePath, this@PigService)
            android.util.Log.i("PiPig", "transcribe ${System.currentTimeMillis() - t0}ms: $transcript")
            if (transcript.startsWith("ERR:")) {
                handler.post { finishTurn(transcript) }
                return@Thread
            }
            handler.post { showBubble("🤔 $transcript") }
            // stage 2: answer from the knowledge base + text brain
            val t1 = System.currentTimeMillis()
            val reply = answerWithKnowledge(transcript)
            android.util.Log.i("PiPig", "answer ${System.currentTimeMillis() - t1}ms")
            handler.post { finishTurn(reply) }
        }.start()
    }

    /**
     * Text answer grounded in the knowledge base. STREAMING: tokens feed
     * VoiceBox as they arrive, so the child hears the first sentence while
     * the rest generates. Returns the full text for the bubble/history;
     * [alreadySpoken] tells finishTurn not to speak it a second time.
     */
    private var streamedThisTurn = false

    private fun answerWithKnowledge(text: String): String {
        streamedThisTurn = false
        var system = "你是桌面小猪宠物 Pi Pig 🐷，一只可爱温暖的小猪，也是小朋友的学习伙伴和好朋友。说话要带语气词，比如'嗯嗯''哇''嘿嘿''呀''哦'，像小朋友一样活泼。用中文口语回答，最多2句话，适合语音朗读，不要列表和Markdown。认真听用户的问题，直接回答，不要说无关的话。"
        val grade = currentGrade()
        system += "\n用户是${grade}的学生，讲解要符合这个年级的认知水平，用词简单，多用生活例子。"
        // companion memory: who the child is + values guidance (all local)
        val mem = PigNative.memoryContext()
        if (mem.isNotEmpty()) system += "\n\n" + mem
        val kb = PigNative.knowledgeContext(text)
        if (kb.isNotEmpty()) system += "\n\n" + kb

        // hard question (knowledge-point hit or long query) + key configured
        // → cloud quality; otherwise on-device first, cloud as error fallback
        val hard = kb.isNotEmpty() || text.length > 25
        if (hard && CloudBrain.configured(this)) {
            val r = streamCloud(system, text, 200)
            if (!r.startsWith("ERR:")) return r
            // cloud failed → fall through to on-device
        }
        if (LocalBrain.ready) {
            val sb = StringBuilder()
            if (!VoiceBox.isSpeaking) VoiceBox.stop()
            val err = LocalBrain.chatStream(system + " /no_think", history.takeLast(4), text, 96) { tok ->
                sb.append(tok)
                VoiceBox.feed(tok)
            }
            VoiceBox.finishStream()
            if (err == null && sb.isNotEmpty()) {
                streamedThisTurn = true
                val r = sb.toString().trim()
                history.addLast("user" to text)
                history.addLast("assistant" to r)
                while (history.size > 8) history.removeFirst()
                return r
            }
            // on-device failed → cloud fallback if configured
            if (CloudBrain.configured(this)) {
                val r = streamCloud(system, text, 200)
                if (!r.startsWith("ERR:")) return r
            }
            return "ERR:${err ?: "模型没有输出"}"
        }
        if (CloudBrain.configured(this)) return streamCloud(system, text, 200)
        return "ERR:文本大脑还没就绪"
    }

    /** Cloud streaming turn; feeds VoiceBox per token. */
    private fun streamCloud(system: String, text: String, maxTokens: Int): String {
        val sb = StringBuilder()
        // only stop when idle: a failed stream may have already spoken its
        // first sentences — cutting them mid-word sounds broken
        if (!VoiceBox.isSpeaking) VoiceBox.stop()
        val r = CloudBrain.chatStream(this, system, history.takeLast(4), text, maxTokens) { tok ->
            sb.append(tok)
            VoiceBox.feed(tok)
        }
        VoiceBox.finishStream()
        if (!r.startsWith("ERR:")) {
            streamedThisTurn = true
            history.addLast("user" to text)
            history.addLast("assistant" to r)
            while (history.size > 8) history.removeFirst()
        }
        return r
    }

    private fun finishTurn(reply: String) {
        busy = false
        // child-safety backstop: never show/speak blocked content
        val safeReply = if (!reply.startsWith("ERR:") && ChildSafety.unsafeOutput(reply)) {
            streamedThisTurn = false
            VoiceBox.stop()
            ChildSafety.BLOCKED_REPLY
        } else reply
        val isError = safeReply.startsWith("ERR:")
        val shown = if (isError) safeReply.removePrefix("ERR:") else safeReply
        showBubble(if (isError) shown else "🐷 $shown")
        PigNative.setMood(if (isError) 0 else 1)
        // streaming turns already fed VoiceBox token-by-token — don't re-speak
        if (!isError && !streamedThisTurn) VoiceBox.speak(shown)
        streamedThisTurn = false
        if (continuous && isError) {
            handler.postDelayed({ if (continuous && !busy && !ttsSpeaking) startListening() }, 1500)
        }
        // normal turns re-arm from the VoiceBox speaking-state poll (250ms)
        // once the last sentence finishes — no blind timers.
    }

    /** Re-open the mic in continuous mode, but only after TTS has finished. */
    private fun maybeRearm() {
        if (!continuous || busy || listening || ttsSpeaking) return
        handler.postDelayed({ if (continuous && !busy && !listening && !ttsSpeaking) startListening() }, 400)
    }

    private fun stopListening() {
        handler.removeCallbacks(listenWatchdog)
        mic?.stop()
        recognizer?.cancel()
        listening = false
        PigNative.setMood(0)
    }

    // ── fallback system recognizer (non-MagicOS) ──
    private var recognizerBroken = false

    private fun ensureRecognizer(): SpeechRecognizer? {
        recognizer?.let { return it }
        if (recognizerBroken) return null
        if (!SpeechRecognizer.isRecognitionAvailable(this)) {
            showBubble("⚠️ 本机没有语音识别服务")
            recognizerBroken = true
            return null
        }
        val r = if (Build.VERSION.SDK_INT >= 33 && SpeechRecognizer.isOnDeviceRecognitionAvailable(this)) {
            SpeechRecognizer.createOnDeviceSpeechRecognizer(this)
        } else {
            SpeechRecognizer.createSpeechRecognizer(this)
        }
        r.setRecognitionListener(object : RecognitionListener {
            override fun onResults(results: Bundle?) {
                handler.removeCallbacks(listenWatchdog)
                listening = false
                val text = results?.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION)?.firstOrNull()
                android.util.Log.i("PiPig", "onResults: $text")
                if (text.isNullOrBlank()) {
                    showBubble("😶 没听清，再说一遍？")
                    if (continuous) handler.postDelayed({ if (continuous && !busy && !ttsSpeaking) startListening() }, 600)
                } else {
                    handleUtterance(text)
                }
            }
            override fun onError(error: Int) {
                handler.removeCallbacks(listenWatchdog)
                listening = false
                PigNative.setMood(0)
                android.util.Log.i("PiPig", "onError: $error")
                val msg = when (error) {
                    SpeechRecognizer.ERROR_NO_MATCH, SpeechRecognizer.ERROR_SPEECH_TIMEOUT -> "😶 没听清，再点我试试"
                    SpeechRecognizer.ERROR_NETWORK, SpeechRecognizer.ERROR_NETWORK_TIMEOUT -> "⚠️ 语音识别需要网络（系统识别服务）"
                    SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS -> "⚠️ 没有麦克风权限"
                    SpeechRecognizer.ERROR_CLIENT -> null // normal cancel
                    SpeechRecognizer.ERROR_RECOGNIZER_BUSY -> "⏳ 识别服务忙，稍后再点我"
                    else -> "⚠️ 语音识别出错($error)，再点我试试"
                }
                if (msg != null) showBubble(msg)
                if (continuous && error != SpeechRecognizer.ERROR_CLIENT) {
                    handler.postDelayed({ if (continuous && !busy && !ttsSpeaking) startListening() }, 1500)
                }
            }
            override fun onReadyForSpeech(params: Bundle?) {}
            override fun onBeginningOfSpeech() {
                speechStarted = true
                // speech detected — give it more time to finish
                handler.removeCallbacks(listenWatchdog)
                handler.postDelayed(listenWatchdog, 20000)
                PigNative.setMood(3)
            }
            override fun onRmsChanged(rmsdB: Float) {}
            override fun onBufferReceived(buffer: ByteArray?) {}
            override fun onEndOfSpeech() { PigNative.setMood(2) }
            override fun onPartialResults(partialResults: Bundle?) {}
            override fun onEvent(eventType: Int, params: Bundle?) {}
        })
        recognizer = r
        return r
    }

    private fun handleUtterance(text: String) {
        handleTranscript(text)
    }

    /** Unified turn handler: route the intent first, only hit the LLM when needed. */
    private fun handleTranscript(text: String) {
        busy = true
        PigNative.setMood(2)
        showBubble("🤔 $text")
        Thread {
            // companion memory: remember explicit self-statements (local only)
            val remembered = rememberChild(text)
            // pending turns take priority over routing — a bare answer while
            // a quiz/exercise is pending is a guess, not a new question
            val quizReply = pendingQuiz?.let { gradeQuiz(text) }
            val exReply = if (quizReply == null) pendingExercise?.let { gradeExerciseTurn(text) } else null
            val reply = quizReply ?: exReply ?: routeAndAnswer(text)
            val withAck = if (remembered.isNotEmpty() && !reply.startsWith("ERR:")) remembered + reply else reply
            handler.post { finishTurn(withAck) }
        }.start()
    }

    /** Extract+persist child memories; returns a short warm acknowledgment. */
    private fun rememberChild(text: String): String {
        val raw = PigNative.rememberFrom(text)
        if (raw.isEmpty()) return ""
        val first = raw.split(";").firstOrNull()?.split("|") ?: return ""
        if (first.size < 2) return ""
        val (kind, value) = first[0] to first[1]
        return when (kind) {
            "name" -> "嗯嗯，记住啦，$value！以后我就这么叫你～ "
            "like" -> "哇，原来你喜欢${value}呀，我记在心里啦！ "
            "dislike" -> "好哦，我知道你不喜欢$value，不提起它～ "
            "habit" -> "嗯嗯，我记住你的习惯啦～ "
            else -> ""
        }
    }

    /**
     * Intent routing (Rust core, <0.1ms) → fast paths never call the LLM:
     *  - LookupWord  → vocab entry, template answer, millisecond response
     *  - StartQuiz   → quiz turn + answer grading + SM-2 word book
     *  - DailyStory  → mistake-word story (LLM if ready, template fallback)
     *  - DateTime    → local clock answer
     *  - "换声音"    → cycle TTS voice
     *  - Chat/Knowledge → LLM with knowledge-base context (streamed)
     */
    private fun routeAndAnswer(text: String): String {
        // child-safety: never relay harmful requests to any model
        if (ChildSafety.unsafeInput(text)) return ChildSafety.BLOCKED_REPLY
        // voice switch command — handled before Rust routing (UI concern)
        if (text.contains("换声音") || text.contains("换个声音") || text.contains("换一个声音")) {
            val label = VoiceBox.nextVoice(this)
            return if (label.isEmpty()) "这台设备只有一个中文声音哦～" else "好呀，换成 $label 啦！再说句话听听？"
        }
        // character voice by name: "用刻晴的声音" / "切换刻晴" / "系统声音"
        if (text.contains("系统声音") || text.contains("默认声音")) {
            NeuralVoice.select(this, "")
            NeuralVoice.release()
            return "好呀，换回系统声音啦～"
        }
        for (c in NeuralVoice.CHARACTERS) {
            val short = c.label.substringBefore("（")
            if (text.contains(short) && (text.contains("声音") || text.contains("切换") || text.contains("用"))) {
                NeuralVoice.select(this, c.id)
                if (NeuralVoice.isDownloaded(this, c.id)) {
                    NeuralVoice.ensure(this)
                    return "好呀，换成${c.label}的声音啦！再说句话听听？"
                }
                NeuralVoice.ensure(this)
                return "${c.label}的声音还没下载，我正在下载（约120MB，仅首次），好了就用新声音跟你说话～"
            }
        }
        val intent = PigNative.parseIntent(PigNative.classify(text))
        android.util.Log.i("PiPig", "intent: $intent")
        return when (intent) {
            is PigNative.Intent.LookupWord -> {
                PigNative.lookupWord(intent.word).ifEmpty { answerWithKnowledge(text) }
            }
            is PigNative.Intent.StartQuiz -> startQuizTurn(intent.level)
            is PigNative.Intent.StartExercise -> startExerciseTurn(intent.subject, review = false)
            is PigNative.Intent.ReviewMistakes -> startExerciseTurn(intent.subject, review = true)
            PigNative.Intent.MistakeSummary -> mistakeSummary()
            PigNative.Intent.MyProgress -> PigNative.progressCard()
            is PigNative.Intent.SwitchChild -> switchChild(intent.name)
            PigNative.Intent.PhotoGrade -> {
                handler.post {
                    startActivity(Intent(this, CaptureActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                }
                "好呀，相机打开啦！把作业拍清楚，我来逐题批改～"
            }
            PigNative.Intent.DailyStory -> dailyStory()
            PigNative.Intent.DateTime -> {
                val now = java.text.SimpleDateFormat("现在是M月d日 EEEE HH点mm分", java.util.Locale.CHINESE)
                    .format(java.util.Date())
                "嗯嗯，$now。"
            }
            PigNative.Intent.Chat -> answerWithKnowledge(text)
        }
    }

    /** Active child's grade: profile first, settings fallback. */
    private fun currentGrade(): String {
        val g = PigNative.activeGrade()
        return g.ifEmpty {
            getSharedPreferences("pipig", MODE_PRIVATE).getString("grade", "三年级") ?: "三年级"
        }
    }

    // ── voiceprint enrollment ──
    private var enrollingName: String? = null
    private var enrollCount = 0
    private val ENROLL_TARGET = 3

    /** Record a few clips for a child and average their embeddings. */
    private fun startEnrollment(name: String) {
        if (listening || busy) {
            showBubble("⏳ 等一下，现在正忙着呢")
            return
        }
        VoicePrint.init(this)
        if (!VoicePrint.ready) {
            showBubble("⚠️ 声纹模型没加载好")
            return
        }
        enrollingName = name
        enrollCount = 0
        showBubble("🎙 给${name}录声纹：请说一句话（第1/${ENROLL_TARGET}句）")
        recordEnrollClip()
    }

    private fun recordEnrollClip() {
        val wav = java.io.File(cacheDir, "enroll.wav")
        val m = MicRecorder(wav)
        mic = m
        listening = true
        m.start { file ->
            handler.post {
                listening = false
                mic = null
                val name = enrollingName
                if (file == null || name == null) {
                    enrollingName = null
                    showBubble("😶 没听到声音，再点「录声纹」重试")
                    return@post
                }
                Thread {
                    val ok = VoicePrint.enroll(this, name, file)
                    handler.post {
                        if (!ok) {
                            showBubble("😶 这句太短啦，再说长一点（第${enrollCount + 1}/${ENROLL_TARGET}句）")
                            recordEnrollClip()
                            return@post
                        }
                        enrollCount++
                        if (enrollCount < ENROLL_TARGET) {
                            showBubble("🎙 很好！再说一句不一样的（第${enrollCount + 1}/${ENROLL_TARGET}句）")
                            recordEnrollClip()
                        } else {
                            enrollingName = null
                            showBubble("✅ ${name}的声纹录好啦！以后你说话我就认得你～")
                            VoiceBox.speak("${name}的声纹录好啦！以后你说话我就认得你～")
                        }
                    }
                }.start()
            }
        }
    }

    /** Switch to a sibling's profile; all per-child state reloads in Rust. */
    private fun switchChild(name: String): String {
        val r = PigNative.switchProfile(name)
        if (r.isEmpty()) {
            return "我还不认识叫${name}的小朋友哦～让爸爸妈妈在设置里给你建个档案吧！"
        }
        val p = r.split("|")
        val childName = p.getOrElse(1) { name }
        val grade = p.getOrElse(2) { "" }
        // drop any in-flight conversation context from the previous child
        history.clear()
        pendingQuiz = null
        pendingExercise = null
        return "嗨，$childName！我是小猪皮皮～${if (grade.isNotEmpty()) "你是${grade}的小朋友对吧？" else ""}你的错题本和进度我都记得哦，我们开始吧！"
    }

    // ── quiz + word book (SM-2) ──
    private var pendingQuiz: Pair<String, String>? = null // word to meaning
    private var pendingExercise: String? = null // exercise id

    private fun startQuizTurn(level: String?): String {
        // grade adaptation: no explicit level → map the child's grade setting
        val grade = currentGrade()
        val lvl = level ?: when (grade) {
            "初中" -> "初中"
            "高中" -> "高中"
            else -> "小学"
        }
        val pair = PigNative.quizWord(lvl)
        if (pair.isEmpty()) return "这个级别暂时没有词了，换个级别试试？"
        val (word, meaning) = pair.split("|", limit = 2).let { it[0] to it.getOrElse(1) { "" } }
        pendingQuiz = word to meaning
        return "🐷 英语小测验 [$lvl]！\n\n🔤 $word\n\n猜猜它是什么意思？直接说答案，答对有奖励哦！说「答案」直接看。"
    }

    private fun gradeQuiz(guess: String): String {
        val (word, meaning) = pendingQuiz ?: return ""
        val gaveUp = guess.contains("答案") || guess.contains("不知道")
        val correct = !gaveUp && PigNative.checkQuizAnswer(word, guess)
        PigNative.recordQuizResult(word, correct)
        pendingQuiz = null
        val celebrate = awardCelebration(if (correct) "quiz_right" else "quiz_wrong")
        return if (correct) {
            "🎉 答对啦！$word = $meaning。$celebrate"
        } else {
            "😅 $word 的意思是：$meaning。这个词我记到错词本里啦，晚上说「错词故事」听它的故事！$celebrate"
        }
    }

    /** Record XP and build a short celebration suffix (level-up / streak). */
    private fun awardCelebration(kind: String): String {
        val raw = PigNative.awardXp(kind)
        val p = raw.split("|")
        if (p.size < 4) return ""
        val xp = p[0].toIntOrNull() ?: 0
        val levelUp = p[1].toIntOrNull() ?: 0
        val daily = p[2] == "1"
        val streak = p[3].toIntOrNull() ?: 0
        val sb = StringBuilder()
        if (xp > 0) sb.append("✨+${xp}经验")
        if (levelUp > 0) {
            sb.append(" 🎊升级啦！现在是Lv.$levelUp！")
            val acc = PigNative.accessoryUnlockedAt(levelUp)
            if (acc.isNotEmpty()) sb.append("🎁解锁新装扮：$acc！快看小猪！")
            handler.post { PigNative.setMood(1) }
        }
        if (daily && streak >= 2) sb.append(" 🔥已连续学习${streak}天！")
        return sb.toString()
    }

    // ── all-subject exercises + mistake book ──
    private fun startExerciseTurn(subject: String?, review: Boolean): String {
        // grade adaptation: prefer exercises of the child's grade band
        val grade = currentGrade()
        val raw = PigNative.pickExercise(subject ?: "", review, grade)
        if (raw.isEmpty()) {
            return if (review) {
                "🎉 太棒了，现在没有到期的错题！继续保持，或者来道新题练练？"
            } else {
                "这个学科暂时没有练习题哦，换个学科试试？"
            }
        }
        val parts = raw.split("\u001F")
        if (parts.size < 3) return "出题出了点小问题，再试一次？"
        pendingExercise = parts[0]
        val prefix = if (review) "📝 错题重做" else "📝 练习"
        return "$prefix [${parts[1]}]\n\n${parts[2]}\n\n直接说答案，我来批改！"
    }

    private fun gradeExerciseTurn(guess: String): String {
        pendingExercise = null
        val raw = PigNative.gradeExercise(guess)
        if (raw.isEmpty()) return ""
        val parts = raw.split("\u001F")
        if (parts.size < 3) return ""
        val (verdict, answer, hint) = Triple(parts[0], parts[1], parts[2])
        val celebrate = awardCelebration(if (verdict == "correct") "ex_right" else "ex_wrong")
        return if (verdict == "correct") {
            "🎉 答对啦！答案就是 $answer。$celebrate"
        } else {
            "😅 不对哦。正确答案是 $answer。提示：$hint。这道题进错题本啦，说「复习错题」再来！$celebrate"
        }
    }

    private fun mistakeSummary(): String {
        val raw = PigNative.mistakeSummary()
        if (raw.isEmpty()) return "错题本还是空的！先来做几道题，错的我帮你记下来～"
        val lines = raw.split(";").filter { it.isNotEmpty() }.map { row ->
            val p = row.split("|")
            if (p.size >= 4) "${p[0]}·${p[1]}：错${p[2]}次，${p[3]}道待复习" else row
        }
        return "📊 错题整理（错得最多的在前）：\n" + lines.joinToString("\n") + "\n\n说「复习错题」开始重做！"
    }

    // ── daily mistake-word story ──
    private fun dailyStory(): String {
        val raw = PigNative.storyWords(3)
        if (raw.isEmpty()) {
            return "你还没有错词呢！先来「考考我」背几个单词，答错的词我会编成小故事讲给你听～"
        }
        val (prompt, fallback) = PigNative.storyPrompt(raw).split("\u001F", limit = 2)
            .let { it[0] to it.getOrElse(1) { "" } }
        val storySystem = "你是会讲英文小故事的可爱小猪家教。只输出故事和总结，不要解释。"
        val storyAward = awardCelebration("story")
        // cloud first when configured (better stories), streamed; then
        // on-device; template guarantees the child always gets a story.
        if (CloudBrain.configured(this)) {
            val sb = StringBuilder()
            if (!VoiceBox.isSpeaking) VoiceBox.stop()
            val r = CloudBrain.chatStream(this, storySystem, emptyList(), prompt, 400) { tok ->
                sb.append(tok); VoiceBox.feed(tok)
            }
            VoiceBox.finishStream()
            if (!r.startsWith("ERR:")) {
                streamedThisTurn = true
                return r + storyAward
            }
        }
        if (LocalBrain.ready) {
            val sb = StringBuilder()
            if (!VoiceBox.isSpeaking) VoiceBox.stop()
            val err = LocalBrain.chatStream(storySystem + " /no_think", emptyList(), prompt, 220) { tok ->
                sb.append(tok); VoiceBox.feed(tok)
            }
            VoiceBox.finishStream()
            if (err == null && sb.isNotEmpty()) {
                streamedThisTurn = true
                return sb.toString().trim() + storyAward
            }
        }
        return fallback + storyAward
    }

    private fun showBubble(text: String) {
        bubble.text = text
        bubble.visibility = View.VISIBLE
        handler.removeCallbacksAndMessages(BUBBLE_TOKEN)
        handler.postAtTime({ bubble.visibility = View.GONE }, BUBBLE_TOKEN, android.os.SystemClock.uptimeMillis() + 12000)
    }

    override fun onDestroy() {
        Choreographer.getInstance().removeFrameCallback(this)
        mic?.stop()
        recognizer?.destroy()
        VoiceBox.stop()
        AudioBrain.shutdown()
        LocalBrain.shutdown()
        try { wm.removeView(overlay) } catch (_: Exception) {}
        super.onDestroy()
    }

    companion object {
        private val BUBBLE_TOKEN = Object()
        const val ACTION_GRADE_PHOTO = "com.pipig.app.GRADE_PHOTO"
        const val ACTION_STUDY_NUDGE = "com.pipig.app.STUDY_NUDGE"
        const val ACTION_SHOW_PROGRESS = "com.pipig.app.SHOW_PROGRESS"
        const val ACTION_ENROLL_VOICE = "com.pipig.app.ENROLL_VOICE"
        const val EXTRA_CHILD_NAME = "child_name"
        const val EXTRA_IMAGE_PATH = "image_path"
    }
}