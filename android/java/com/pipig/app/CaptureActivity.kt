package com.pipig.app

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.provider.MediaStore
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast

/**
 * Homework photo capture: camera or gallery. The image is copied into
 * cacheDir/homework.jpg (GenieX needs a real file path, not a content URI),
 * then PigService is told to grade it. No FileProvider needed — the system
 * camera writes to a MediaStore URI we own, and we copy the bytes ourselves.
 */
class CaptureActivity : Activity() {
    private val REQ_CAMERA = 10
    private val REQ_GALLERY = 11
    private var cameraUri: Uri? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val pad = (24 * resources.displayMetrics.density).toInt()
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad * 2, pad, pad)
        }
        root.addView(TextView(this).apply {
            text = "📷 拍照批改作业"
            textSize = 22f
        })
        root.addView(TextView(this).apply {
            text = "把作业平放、光线充足、整页拍清楚。小猪会逐题批改，错的题自动进错题本。\n首次使用需下载视觉模型（约2GB，之后离线）。"
            textSize = 14f
            setPadding(0, pad / 2, 0, pad)
        })
        root.addView(Button(this).apply {
            text = "📸 拍照"
            setOnClickListener { launchCamera() }
        })
        root.addView(Button(this).apply {
            text = "🖼 从相册选择"
            setOnClickListener {
                val i = Intent(Intent.ACTION_PICK, MediaStore.Images.Media.EXTERNAL_CONTENT_URI)
                startActivityForResult(i, REQ_GALLERY)
            }
        })
        setContentView(root)
    }

    private fun launchCamera() {
        // Insert a MediaStore row we own → camera writes there → no FileProvider
        val values = android.content.ContentValues().apply {
            put(MediaStore.Images.Media.TITLE, "pipig_homework")
            put(MediaStore.Images.Media.MIME_TYPE, "image/jpeg")
            put(MediaStore.Images.Media.RELATIVE_PATH, "Pictures/PiPig")
        }
        cameraUri = contentResolver.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, values)
        if (cameraUri == null) {
            Toast.makeText(this, "无法创建照片文件", Toast.LENGTH_SHORT).show()
            return
        }
        val i = Intent(MediaStore.ACTION_IMAGE_CAPTURE).apply {
            putExtra(MediaStore.EXTRA_OUTPUT, cameraUri)
        }
        startActivityForResult(i, REQ_CAMERA)
    }

    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (resultCode != RESULT_OK) { finish(); return }
        val uri = when (requestCode) {
            REQ_CAMERA -> cameraUri
            REQ_GALLERY -> data?.data
            else -> null
        }
        if (uri == null) { finish(); return }
        try {
            val out = java.io.File(cacheDir, "homework.jpg")
            contentResolver.openInputStream(uri)?.use { input ->
                out.outputStream().use { input.copyTo(it) }
            } ?: run { finish(); return }
            // downscale huge photos: the VLM encoder wastes time on 4000px images
            downscale(out, 1600)
            val i = Intent(this, PigService::class.java).apply {
                action = PigService.ACTION_GRADE_PHOTO
                putExtra(PigService.EXTRA_IMAGE_PATH, out.absolutePath)
            }
            startService(i)
            Toast.makeText(this, "📷 已交给小猪批改，稍等哦", Toast.LENGTH_SHORT).show()
        } catch (t: Throwable) {
            Toast.makeText(this, "读取照片失败：${t.message}", Toast.LENGTH_LONG).show()
        }
        finish()
    }

    /** Re-encode to at most [maxDim] on the long edge, in place. */
    private fun downscale(file: java.io.File, maxDim: Int) {
        try {
            val opts = android.graphics.BitmapFactory.Options().apply { inJustDecodeBounds = true }
            android.graphics.BitmapFactory.decodeFile(file.absolutePath, opts)
            val long = maxOf(opts.outWidth, opts.outHeight)
            if (long <= maxDim) return
            var sample = 1
            while (long / (sample * 2) >= maxDim) sample *= 2
            val decodeOpts = android.graphics.BitmapFactory.Options().apply { inSampleSize = sample }
            val bmp = android.graphics.BitmapFactory.decodeFile(file.absolutePath, decodeOpts) ?: return
            file.outputStream().use { bmp.compress(android.graphics.Bitmap.CompressFormat.JPEG, 90, it) }
            bmp.recycle()
        } catch (_: Throwable) { /* keep original on any failure */ }
    }
}