package com.pipig.app

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast

/**
 * Settings / onboarding screen. The pig itself lives in PigService's overlay;
 * this Activity only configures the LLM endpoint and grants permissions.
 * Deliberately tiny: three fields, one button.
 */
class MainActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val prefs = getSharedPreferences("pipig", MODE_PRIVATE)

        val pad = (24 * resources.displayMetrics.density).toInt()
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad * 2, pad, pad)
        }
        // The settings page outgrew one screen (profiles, voices, reminder…).
        // Without a ScrollView everything below the fold — including the SAVE
        // button — was unreachable. Scroll body + pinned save bar at the bottom.
        val scroll = android.widget.ScrollView(this).apply {
            layoutParams = LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f)
        }
        scroll.addView(root)
        val page = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        page.addView(scroll)
        val saveBar = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad / 2, pad, pad / 2)
            setBackgroundColor(0xFFF7F2F4.toInt())
        }
        page.addView(saveBar)
        root.addView(TextView(this).apply {
            text = "🐷 Pi Pig — 语音桌面小猪"
            textSize = 22f
        })
        root.addView(TextView(this).apply {
            text = "小猪会在桌面上跑来跑去。点它一下说话，再点一下停止；双击切换持续对话。回复自动朗读。\n默认用骁龙 NPU 端侧模型（Qwen3-4B），首次联网下载约 2.4GB，之后完全离线。不填 API Key 也能用；填了则难题和故事自动用云端，回答更好。"
            textSize = 14f
        })

        val mirror = android.widget.CheckBox(this).apply {
            text = "从国内镜像（ModelScope）下载模型"
            // Default ON in China locale — HuggingFace is unreachable there
            val zh = java.util.Locale.getDefault().language == "zh"
            isChecked = prefs.getString("model_source", if (zh) "ms" else "hf") == "ms"
        }
        root.addView(mirror)

        // ── grade picker: quizzes/exercises filter by the child's grade ──
        root.addView(TextView(this).apply { text = "🎓 孩子的年级（测验和出题按此适配）"; textSize = 13f; setPadding(0, pad / 2, 0, 0) })
        val grades = arrayOf("三年级", "四年级", "五年级", "六年级", "初中", "高中")
        val gradeSpinner = android.widget.Spinner(this)
        gradeSpinner.adapter = android.widget.ArrayAdapter(this, android.R.layout.simple_spinner_dropdown_item, grades)
        gradeSpinner.setSelection(grades.indexOf(prefs.getString("grade", "三年级")).coerceAtLeast(0))
        root.addView(gradeSpinner)

        // ── child profiles: multi-child households ──
        // Each child gets isolated memory/mistakes/progress. The child says
        // "我是小明" to switch; guardian manages the list here.
        root.addView(TextView(this).apply {
            text = "👧👦 孩子档案（多个孩子各自独立记忆/错题/进度）"
            textSize = 13f; setPadding(0, pad, 0, 0)
        })
        val profileList = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        root.addView(profileList)
        fun refreshProfiles() {
            profileList.removeAllViews()
            val raw = PigNative.listProfiles()
            if (raw.isEmpty()) {
                profileList.addView(TextView(this).apply {
                    text = "还没有档案。添加后孩子说「我是XX」即可切换。"
                    textSize = 12f
                })
                return
            }
            for (row in raw.split(";")) {
                val p = row.split("|")
                if (p.size < 4) continue
                val id = p[0]; val name = p[1]; val grade = p[2]; val active = p[3] == "1"
                val line = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
                line.addView(Button(this).apply {
                    text = (if (active) "✅ " else "") + "$name（$grade）"
                    setOnClickListener {
                        PigNative.switchProfile(id)
                        refreshProfiles()
                        Toast.makeText(this@MainActivity, "已切换到$name", Toast.LENGTH_SHORT).show()
                    }
                })
                line.addView(Button(this).apply {
                    text = "🎙录声纹"
                    setOnClickListener {
                        if (!ChildSafety.consented(this@MainActivity)) {
                            Toast.makeText(this@MainActivity, "请先勾选家长同意", Toast.LENGTH_SHORT).show()
                            return@setOnClickListener
                        }
                        PigNative.switchProfile(id)
                        val i = Intent(this@MainActivity, PigService::class.java).apply {
                            action = PigService.ACTION_ENROLL_VOICE
                            putExtra(PigService.EXTRA_CHILD_NAME, name)
                        }
                        if (Build.VERSION.SDK_INT >= 26) startForegroundService(i) else startService(i)
                        Toast.makeText(this@MainActivity, "让${name}对着小猪说3句话", Toast.LENGTH_LONG).show()
                        finish()
                    }
                })
                line.addView(Button(this).apply {
                    text = "删除"
                    setOnClickListener {
                        android.app.AlertDialog.Builder(this@MainActivity)
                            .setTitle("删除档案")
                            .setMessage("删除${name}的档案会同时删除TA的记忆、错题本、进度和声纹，无法恢复。确定吗？")
                            .setPositiveButton("删除") { _, _ ->
                                PigNative.removeProfile(id)
                                VoicePrint.remove(this@MainActivity, name)
                                refreshProfiles()
                            }
                            .setNegativeButton("取消", null)
                            .show()
                    }
                })
                profileList.addView(line)
            }
        }
        val newName = EditText(this).apply { hint = "孩子名字（如：小明）" }
        root.addView(newName)
        val newGrade = android.widget.Spinner(this)
        newGrade.adapter = android.widget.ArrayAdapter(this, android.R.layout.simple_spinner_dropdown_item, grades)
        root.addView(newGrade)
        root.addView(Button(this).apply {
            text = "➕ 添加孩子档案"
            setOnClickListener {
                val n = newName.text.toString().trim()
                if (n.isEmpty()) {
                    Toast.makeText(this@MainActivity, "请先填名字", Toast.LENGTH_SHORT).show()
                    return@setOnClickListener
                }
                val r = PigNative.addProfile(n, grades[newGrade.selectedItemPosition])
                if (r.isEmpty()) {
                    Toast.makeText(this@MainActivity, "名字重复或太长啦", Toast.LENGTH_SHORT).show()
                } else {
                    newName.setText("")
                    refreshProfiles()
                    Toast.makeText(this@MainActivity, "已添加$n，让TA说「我是$n」就能切换", Toast.LENGTH_LONG).show()
                }
            }
        })
        refreshProfiles()

        // ── guardian consent (child-privacy compliance gate) ──
        root.addView(TextView(this).apply {
            text = "👨‍👩‍👧 家长确认（首次必读）"
            textSize = 13f; setPadding(0, pad, 0, 0)
        })
        root.addView(TextView(this).apply {
            text = "本应用会录制孩子的语音用于识别。默认全部在设备本地处理，不上传。若启用云端增强，转写后的文字（不含音频）会发送到您配置的 API 服务商。请家长阅读并同意后使用。"
            textSize = 12f
        })
        val consent = android.widget.CheckBox(this).apply {
            text = "我是家长/监护人，已阅读并同意上述说明"
            isChecked = ChildSafety.consented(this@MainActivity)
        }
        root.addView(consent)
        val cloudOk = android.widget.CheckBox(this).apply {
            text = "允许云端增强（需填 API Key；仅发送文字，不发送录音）"
            isChecked = ChildSafety.cloudAllowed(this@MainActivity)
        }
        root.addView(cloudOk)

        fun field(label: String, key: String, default: String, password: Boolean = false): EditText {
            root.addView(TextView(this).apply { text = label; textSize = 13f; setPadding(0, pad / 2, 0, 0) })
            return EditText(this).apply {
                setText(prefs.getString(key, default))
                if (password) inputType = android.text.InputType.TYPE_CLASS_TEXT or android.text.InputType.TYPE_TEXT_VARIATION_PASSWORD
                root.addView(this)
            }
        }
        val url = field("Base URL（可选：云端备用接口）", "base_url", "https://api.deepseek.com/v1")
        val key = field("API Key（可选：不填则纯端侧；加密存储）", "api_key_display", SecurePrefs.apiKey(this), password = true)
        val model = field("云端模型（可选）", "model", "deepseek-chat")

        // SAVE lives in the pinned bottom bar — always visible, never scrolled away
        saveBar.addView(Button(this).apply {
            text = "💾 保存并启动小猪"
            setOnClickListener {
                if (!consent.isChecked) {
                    Toast.makeText(this@MainActivity, "请家长先勾选同意说明，再启动小猪", Toast.LENGTH_LONG).show()
                    scroll.post { scroll.smoothScrollTo(0, consent.top) }
                    return@setOnClickListener
                }
                ChildSafety.recordConsent(this@MainActivity, cloudOk.isChecked)
                prefs.edit()
                    .putString("base_url", url.text.toString().trim())
                    .putString("model", model.text.toString().trim())
                    .putString("grade", grades[gradeSpinner.selectedItemPosition])
                    .putString("model_source", if (mirror.isChecked) "ms" else "hf")
                    .apply()
                SecurePrefs.put(this@MainActivity, "api_key", key.text.toString().trim())
                if (!Settings.canDrawOverlays(this@MainActivity)) {
                    Toast.makeText(this@MainActivity, "请允许「显示在其他应用上层」，小猪才能出现在桌面", Toast.LENGTH_LONG).show()
                    startActivity(Intent(Settings.ACTION_MANAGE_OVERLAY_PERMISSION, Uri.parse("package:$packageName")))
                    return@setOnClickListener
                }
                requestPermissions(arrayOf(android.Manifest.permission.RECORD_AUDIO), 1)
                prefs.edit().putBoolean("setup_done", true).apply()
                startPig()
                finish()
            }
        })

        root.addView(Button(this).apply {
            text = "📷 拍照批改作业"
            setOnClickListener {
                startActivity(Intent(this@MainActivity, CaptureActivity::class.java))
            }
        })

        // ── daily study reminder (guardian opt-in) ──
        val reminderOn = android.widget.CheckBox(this).apply {
            text = "⏰ 每天提醒学习（打卡保连续，听错词故事）"
            isChecked = StudyReminder.enabled(this@MainActivity)
        }
        root.addView(reminderOn)
        val hours = arrayOf("17:00", "18:00", "19:00", "20:00", "21:00")
        val hourPicker = android.widget.Spinner(this)
        hourPicker.adapter = android.widget.ArrayAdapter(this, android.R.layout.simple_spinner_dropdown_item, hours)
        hourPicker.setSelection((StudyReminder.hour(this) - 17).coerceIn(0, 4))
        root.addView(hourPicker)
        reminderOn.setOnCheckedChangeListener { _, checked ->
            prefs.edit()
                .putBoolean(StudyReminder.KEY_ENABLED, checked)
                .putInt(StudyReminder.KEY_HOUR, 17 + hourPicker.selectedItemPosition)
                .apply()
            StudyReminder.sync(this@MainActivity)
            if (checked && Build.VERSION.SDK_INT >= 33) {
                requestPermissions(arrayOf(android.Manifest.permission.POST_NOTIFICATIONS), 2)
            }
        }
        hourPicker.onItemSelectedListener = object : android.widget.AdapterView.OnItemSelectedListener {
            override fun onItemSelected(p: android.widget.AdapterView<*>?, v: android.view.View?, pos: Int, id: Long) {
                prefs.edit().putInt(StudyReminder.KEY_HOUR, 17 + pos).apply()
                StudyReminder.sync(this@MainActivity)
            }
            override fun onNothingSelected(p: android.widget.AdapterView<*>?) {}
        }

        // ── OEM keep-alive: battery-optimization whitelist ──
        // MagicOS/MIUI/ColorOS kill background services aggressively; the
        // whitelist is the one lever an app can pull itself. Auto-start
        // settings are OEM-specific and need manual guidance (toast below).
        root.addView(Button(this).apply {
            text = "🔋 允许后台运行（防止小猪被系统杀掉）"
            setOnClickListener {
                try {
                    val pm = getSystemService(android.os.PowerManager::class.java)
                    if (!pm.isIgnoringBatteryOptimizations(packageName)) {
                        startActivity(Intent(android.provider.Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS,
                            Uri.parse("package:$packageName")))
                    } else {
                        Toast.makeText(this@MainActivity, "已在白名单里啦！若仍被杀，请在系统设置里允许小猪「自启动」", Toast.LENGTH_LONG).show()
                    }
                } catch (t: Throwable) {
                    Toast.makeText(this@MainActivity, "请在系统设置→电池→应用耗电管理里允许小猪后台运行", Toast.LENGTH_LONG).show()
                }
            }
        })

        // ── neural character voices (anime/game timbres, VITS on CPU) ──
        root.addView(TextView(this).apply {
            text = "🌟 人物声音（动画/游戏角色音色，首次下载约120MB）"
            textSize = 13f; setPadding(0, pad, 0, 0)
        })
        val charNames = arrayOf("系统声音（默认）") + NeuralVoice.CHARACTERS.map { it.label }.toTypedArray()
        val charSpinner = android.widget.Spinner(this)
        charSpinner.adapter = android.widget.ArrayAdapter(this, android.R.layout.simple_spinner_dropdown_item, charNames)
        val curChar = NeuralVoice.selected(this)
        charSpinner.setSelection(if (curChar.isEmpty()) 0 else NeuralVoice.CHARACTERS.indexOfFirst { it.id == curChar } + 1)
        root.addView(charSpinner)
        val charStatus = TextView(this).apply { textSize = 12f }
        root.addView(charStatus)
        root.addView(Button(this).apply {
            text = "🔊 试听人物声音"
            setOnClickListener {
                val pos = charSpinner.selectedItemPosition
                if (pos == 0) {
                    NeuralVoice.select(this@MainActivity, "")
                    NeuralVoice.release()
                    VoiceBox.speak("你好呀！我是小猪皮皮，这是系统声音。")
                    charStatus.text = "已切回系统声音"
                    return@setOnClickListener
                }
                val c = NeuralVoice.CHARACTERS[pos - 1]
                NeuralVoice.select(this@MainActivity, c.id)
                charStatus.text = "⏳ 准备${c.label}的声音…"
                isEnabled = false
                NeuralVoice.ensure(this@MainActivity) { ok ->
                    runOnUiThread {
                        isEnabled = true
                        if (ok) {
                            charStatus.text = "✅ ${c.label}就绪"
                            NeuralVoice.speak("你好呀！我是小猪皮皮，以后由我用这个声音陪你学习哦！")
                        } else {
                            charStatus.text = "⚠️ 下载或加载失败，请重试（需联网）"
                        }
                    }
                }
                // progress ticker while downloading
                Thread {
                    while (NeuralVoice.state == "downloading" || NeuralVoice.state == "loading") {
                        val st = NeuralVoice.statusLine()
                        runOnUiThread { charStatus.text = st }
                        Thread.sleep(1000)
                    }
                }.start()
            }
        })

        // Voice picker: the engine's Chinese voices, with a preview button.
        // Naturalness matters most for a tutor — let the child pick the one
        // they like listening to.
        root.addView(TextView(this).apply {
            text = "🎙 讲解声音（选一个孩子爱听的）"
            textSize = 13f
            setPadding(0, pad, 0, 0)
        })
        val voiceGroup = android.widget.RadioGroup(this)
        val voiceRbs = mutableListOf<android.widget.RadioButton>()
        fun rebuildVoiceGroup() {
            voiceGroup.removeAllViews()
            voiceRbs.clear()
            val opts = VoiceBox.voiceOptions()
            if (opts.isEmpty()) {
                root.addView(TextView(this).apply {
                    text = "（当前引擎没有可选音色，用默认声音）"
                    textSize = 12f
                })
                return
            }
            for ((name, label) in opts) {
                val rb = android.widget.RadioButton(this).apply {
                    text = label.ifEmpty { name }
                    tag = name
                    isChecked = name == VoiceBox.currentVoice()
                }
                rb.setOnCheckedChangeListener { _, checked ->
                    if (checked) VoiceBox.setVoice(this@MainActivity, name)
                }
                voiceGroup.addView(rb)
                voiceRbs.add(rb)
            }
        }
        rebuildVoiceGroup()
        root.addView(voiceGroup)
        root.addView(Button(this).apply {
            text = "🔊 试听这个声音"
            setOnClickListener {
                VoiceBox.speak("你好呀！我是小猪皮皮，以后每天由我给你讲错词小故事哦。")
            }
        })

        // VoiceBox needs the TTS engine for the picker; init early in the UI
        VoiceBox.init(this) { runOnUiThread { rebuildVoiceGroup() } }

        // Knowledge base status + manual update (auto-check runs daily in the
        // service; this button forces an immediate pull from the repo).
        val kbStatus = TextView(this).apply {
            textSize = 13f
            setPadding(0, pad / 2, 0, 0)
            text = "📚 知识库：自动更新（每天检查一次，也可手动）"
        }
        root.addView(kbStatus)
        root.addView(Button(this).apply {
            text = "立即更新知识库"
            setOnClickListener {
                isEnabled = false
                kbStatus.text = "📚 正在从仓库拉取最新知识库…"
                KnowledgeUpdater.checkAsync(this@MainActivity, force = true) { updated, msg ->
                    runOnUiThread {
                        isEnabled = true
                        kbStatus.text = "📚 $msg" + if (updated) "，小猪已用上新数据" else ""
                        Toast.makeText(this@MainActivity, msg, Toast.LENGTH_SHORT).show()
                    }
                }
            }
        })
        // App self-update: manual check button (auto-check runs daily in service)
        val updStatus = TextView(this).apply {
            textSize = 13f; setPadding(0, pad / 2, 0, 0)
            text = "📦 应用版本：v" + packageManager.getPackageInfo(packageName, 0).versionName +
                "（每天自动检查新版本）"
        }
        root.addView(updStatus)
        root.addView(Button(this).apply {
            text = "🔄 检查应用更新"
            setOnClickListener {
                isEnabled = false
                updStatus.text = "📦 正在检查新版本…"
                AppUpdater.checkAsync(this@MainActivity, force = true) { msg ->
                    runOnUiThread {
                        isEnabled = true
                        updStatus.text = "📦 $msg"
                        Toast.makeText(this@MainActivity, msg, Toast.LENGTH_SHORT).show()
                    }
                }
            }
        })
        setContentView(page)

        // Permission granted → straight to the pig (on-device brain needs no key).
        // Pass force_settings=true (adb or long-press shortcut) to always show settings.
        // Consent gate: never auto-start before the guardian agreed (upgrades
        // from pre-consent versions land here and must see the checkbox).
        if (!intent.getBooleanExtra("force_settings", false) &&
            prefs.getBoolean("setup_done", false) && ChildSafety.consented(this) &&
            Settings.canDrawOverlays(this)) {
            startPig()
            finish()
        }
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == 1) startPig()
    }

    private fun startPig() {
        val i = Intent(this, PigService::class.java)
        if (Build.VERSION.SDK_INT >= 26) startForegroundService(i) else startService(i)
    }
}