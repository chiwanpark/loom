package com.chiwanpark.loom

import android.net.Uri
import android.provider.DocumentsContract
import android.widget.Toast
import androidx.compose.runtime.mutableStateMapOf
import com.chiwanpark.loom.ui.formatSize
import java.io.File
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class Downloads(private val app: LoomApplication) {
    private data class Source(val host: String, val instance: String, val path: String)

    private val jobs = mutableStateMapOf<Source, Job>()
    private val directory by lazy {
        File(app.cacheDir, "downloads").apply {
            deleteRecursively()
            mkdirs()
        }
    }

    fun running(link: AgentLink, path: String): Boolean = source(link, path) in jobs

    fun start(link: AgentLink, path: String, target: Uri) {
        val source = source(link, path)
        val name = path.substringAfterLast('/')
        jobs[source]?.cancel()
        val job = app.scope.launch(start = CoroutineStart.LAZY) {
            try {
                val size = save(link, path, target)
                show("Downloaded $name (${formatSize(size)})")
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                show("Could not download $name: ${e.userMessage()}")
            } finally {
                if (jobs[source] === coroutineContext[Job]) jobs.remove(source)
            }
        }
        jobs[source] = job
        job.start()
    }

    fun cancel(link: AgentLink, path: String) {
        jobs.remove(source(link, path))?.cancel()
    }

    private fun source(link: AgentLink, path: String) = Source(link.host, link.instance, path)

    private suspend fun save(link: AgentLink, path: String, target: Uri): ULong {
        var copy: File? = null
        var writing = false
        try {
            val temp = withContext(Dispatchers.IO) {
                File.createTempFile("download", null, directory).also { copy = it }
            }
            val size = link.awaitConnection().saveFile(path, temp.absolutePath, ULong.MAX_VALUE)
            withContext(Dispatchers.IO) {
                val output = app.contentResolver.openOutputStream(target, "wt")
                    ?: throw IOException("The app cannot write to the selected location")
                writing = true
                output.use { out -> temp.inputStream().use { it.copyTo(out) } }
            }
            return size
        } catch (e: Throwable) {
            withContext(NonCancellable + Dispatchers.IO) { discard(target, writing) }
            throw e
        } finally {
            withContext(NonCancellable + Dispatchers.IO) { copy?.delete() }
        }
    }

    private fun discard(target: Uri, written: Boolean) {
        runCatching {
            if (written || isEmpty(target)) DocumentsContract.deleteDocument(app.contentResolver, target)
        }
    }

    private fun isEmpty(target: Uri): Boolean =
        app.contentResolver.openFileDescriptor(target, "r")?.use { it.statSize == 0L } ?: false

    private fun show(message: String) {
        Toast.makeText(app, message, Toast.LENGTH_LONG).show()
    }
}
