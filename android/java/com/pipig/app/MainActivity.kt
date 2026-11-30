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

        fun field(label: String, key: String, default: String, password: Boolean = false): EditText {
            root.addView(TextView(this).apply { text = label; textSize = 13f; setPadding(0, pad / 2, 0, 0) })
            return EditText(this).apply {
                setText(prefs.getString(key, default))
                if (password) inputType = android.text.InputType.TYPE_CLASS_TEXT or android.text.InputType.TYPE_TEXT_VARIATION_PASSWORD
                root.addView(this)
            }
        }
        val url = field("Base URL（可选：云端备用接口）", "base_url", "https://api.deepseek.com/v1")
        val key = field("API Key（可选：不填则纯端侧）", "api_key", "", password = true)
        val model = field("云端模型（可选）", "model", "deepseek-chat")

        root.addView(Button(this).apply {
            text = "保存并启动小猪"
            setOnClickListener {
                prefs.edit()
                    .putString("base_url", url.text.toString().trim())
                    .putString("api_key", key.text.toString().trim())
                    .putString("model", model.text.toString().trim())
                    .putString("model_source", if (mirror.isChecked) "ms" else "hf")
                    .apply()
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
        setContentView(root)

        // Permission granted → straight to the pig (on-device brain needs no key).
        // Pass force_settings=true (adb or long-press shortcut) to always show settings.
        if (!intent.getBooleanExtra("force_settings", false) &&
            prefs.getBoolean("setup_done", false) && Settings.canDrawOverlays(this)) {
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