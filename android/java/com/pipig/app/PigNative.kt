package com.pipig.app

import android.content.Context

/** JNI bridge to the Rust pet core (libpi_pig_android.so). */
object PigNative {
    init { System.loadLibrary("pi_pig_android") }

    external fun initLog()
    external fun loadFrames(idle: ByteArray, blink: ByteArray, tiltL: ByteArray, tiltR: ByteArray, squash: ByteArray)
    external fun init(screenW: Int, screenH: Int, pigHeight: Int)
    external fun setMood(mood: Int) // 0 idle, 1 happy, 2 thinking, 3 talking
    external fun tick(): ByteArray  // RGBA frame, pig-sized
    external fun pigX(): Int
    external fun pigY(): Int
    external fun pigW(): Int
    external fun pigH(): Int
    external fun dragTo(x: Int, y: Int)
    external fun dragEnd()
    external fun chat(baseUrl: String, apiKey: String, model: String, system: String, userText: String): String
    external fun knowledgeContext(query: String): String
    /** (Re)load knowledge JSON from this dir; missing/corrupt files fall back to built-in. */
    external fun reloadKnowledge(dir: String)

    fun loadAssets(ctx: Context) {
        fun read(name: String): ByteArray = ctx.assets.open("frames/$name.png").use { it.readBytes() }
        loadFrames(read("idle"), read("blink"), read("tilt_l"), read("tilt_r"), read("squash"))
    }
}