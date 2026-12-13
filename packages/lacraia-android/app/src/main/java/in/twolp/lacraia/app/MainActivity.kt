package `in`.twolp.lacraia.app

import android.annotation.SuppressLint
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.webkit.WebChromeClient
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.FrameLayout
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.TextView
import androidx.appcompat.app.AlertDialog
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.net.HttpURLConnection
import java.net.URL

class MainActivity : AppCompatActivity() {

    private lateinit var webView: WebView
    private lateinit var statusOverlay: LinearLayout
    private lateinit var statusText: TextView
    private lateinit var statusSpinner: ProgressBar
    private lateinit var retryButton: Button
    private var localMode = false
    private var cockpitLoaded = false

    @SuppressLint("SetJavaScriptEnabled")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        val root = FrameLayout(this).apply {
            setBackgroundColor(0xFF151618.toInt()) // --ferro-bate-pedra
        }

        webView = WebView(this).apply {
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
            setBackgroundColor(0xFF151618.toInt())

            settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = true
                databaseEnabled = true
                allowFileAccess = true
                allowContentAccess = true
                mediaPlaybackRequiresUserGesture = false
                mixedContentMode = WebSettings.MIXED_CONTENT_ALWAYS_ALLOW
                cacheMode = WebSettings.LOAD_DEFAULT
                useWideViewPort = true
                loadWithOverviewMode = true
                userAgentString = "${userAgentString} LacraiaApp/0.2.0 ( contact@2lp.in )"
            }

            webChromeClient = WebChromeClient()
            val localAssetUrl = "file:///android_asset/index.html"
            webViewClient = object : WebViewClient() {
                override fun shouldOverrideUrlLoading(view: WebView?, url: String?): Boolean {
                    return false
                }

                override fun onPageStarted(view: WebView?, url: String?, favicon: android.graphics.Bitmap?) {
                    super.onPageStarted(view, url, favicon)
                    view?.evaluateJavascript("window.LACRAIA_NATIVE = true;", null)
                    // Fallback da injeção da chave master quando o WebView
                    // não suporta document-start script (ver MainActivity).
                    pendingMasterKeyScript?.let { view?.evaluateJavascript(it, null) }
                }

                override fun onReceivedError(view: WebView?, errorCode: Int, description: String?, failingUrl: String?) {
                    super.onReceivedError(view, errorCode, description, failingUrl)
                    if (failingUrl != localAssetUrl) {
                        view?.loadUrl(localAssetUrl)
                    }
                }

                override fun onReceivedError(
                    view: WebView?,
                    request: android.webkit.WebResourceRequest?,
                    error: android.webkit.WebResourceError?
                ) {
                    super.onReceivedError(view, request, error)
                    if (request?.isForMainFrame == true) {
                        val failing = request.url?.toString()
                        if (failing != null && failing != localAssetUrl) {
                            view?.loadUrl(localAssetUrl)
                        }
                    }
                }
            }
        }

        root.addView(webView)

        // Overlay de espera do core local (modo standalone, ticket #91)
        statusText = TextView(this).apply {
            setTextColor(0xFFF2F2F2.toInt())
            textSize = 14f
            gravity = Gravity.CENTER
            text = getString(R.string.core_starting)
        }
        statusSpinner = ProgressBar(this)
        retryButton = Button(this).apply {
            text = getString(R.string.core_retry)
            visibility = View.GONE
            setOnClickListener { waitForCore() }
        }
        statusOverlay = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
            setBackgroundColor(0xFF151618.toInt())
            layoutParams = FrameLayout.LayoutParams(
                FrameLayout.LayoutParams.MATCH_PARENT,
                FrameLayout.LayoutParams.MATCH_PARENT
            )
            visibility = View.GONE
            addView(statusSpinner)
            addView(statusText)
            addView(retryButton)
        }
        root.addView(statusOverlay)
        setContentView(root)

        // Automotive immersive mode: hide system bars for full screen wall-of-sound experience
        window.decorView.systemUiVisibility = (
            View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                or View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                or View.SYSTEM_UI_FLAG_FULLSCREEN
                or View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
        )

        val prefs = getSharedPreferences("lacraia_prefs", MODE_PRIVATE)
        val savedEndpoint = prefs.getString("server_endpoint", null)
        val localAssetUrl = "file:///android_asset/index.html"
        val remoteUrl = intent?.getStringExtra("TARGET_URL") ?: savedEndpoint

        if (remoteUrl != null) {
            // Modo servidor remoto (comportamento anterior): sem core local.
            webView.loadUrl(remoteUrl)
        } else {
            // Modo standalone: sobe o core embarcado via CoreService e só
            // libera o cockpit quando o /health responder (ticket #91).
            localMode = true
            requestNotificationPermissionIfNeeded()
            injectMasterKeyBeforePageScripts()
            startCoreService()
            waitForCore()
        }
    }

    private fun requestNotificationPermissionIfNeeded() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            requestPermissions(arrayOf(android.Manifest.permission.POST_NOTIFICATIONS), 9101)
        }
    }

    private fun startCoreService() {
        val intent = Intent(this, CoreService::class.java)
        ContextCompat.startForegroundService(this, intent)
    }

    /**
     * Injeta a chave master no cockpit pelo mecanismo que ele já usa
     * (`localStorage["lacraia_master_key"]`, o mesmo destino do parâmetro
     * `?master_key=`), antes dos scripts da página rodarem.
     */
    private fun injectMasterKeyBeforePageScripts() {
        val key = CoreKeyStore.getOrCreate(this)
        // A chave é hex gerada pelo app; sem caracteres especiais para escapar.
        val script = "localStorage.setItem('lacraia_master_key', '$key');"
        if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
            WebViewCompat.addDocumentStartJavaScript(webView, script, setOf("*"))
        } else {
            // Fallback: injeta no onPageStarted via evaluateJavascript no
            // WebViewClient já configurado não é possível aqui; usa-se a
            // carga com âncora de script na próxima navegação principal.
            pendingMasterKeyScript = script
        }
    }

    private fun waitForCore() {
        statusOverlay.visibility = View.VISIBLE
        statusSpinner.visibility = View.VISIBLE
        retryButton.visibility = View.GONE
        statusText.text = getString(R.string.core_starting)

        Thread({
            val deadlineMs = System.currentTimeMillis() + CORE_HEALTH_TIMEOUT_MS
            var alive = false
            while (System.currentTimeMillis() < deadlineMs) {
                if (isCoreHealthy()) {
                    alive = true
                    break
                }
                try {
                    Thread.sleep(300)
                } catch (_: InterruptedException) {
                    break
                }
            }
            runOnUiThread {
                if (alive) {
                    statusOverlay.visibility = View.GONE
                    if (!cockpitLoaded) {
                        cockpitLoaded = true
                        webView.loadUrl("file:///android_asset/index.html")
                    }
                } else {
                    statusSpinner.visibility = View.GONE
                    statusText.text = getString(R.string.core_failed)
                    retryButton.visibility = View.VISIBLE
                    // Se o serviço morreu, tenta subir de novo no retry.
                    startCoreService()
                }
            }
        }, "lacraia-health-wait").start()
    }

    private fun isCoreHealthy(): Boolean {
        return try {
            val conn = URL("http://127.0.0.1:${CoreBridge.CORE_PORT}/health")
                .openConnection() as HttpURLConnection
            conn.connectTimeout = 400
            conn.readTimeout = 400
            conn.requestMethod = "GET"
            val ok = conn.responseCode == 200
            conn.disconnect()
            ok
        } catch (_: Exception) {
            false
        }
    }

    companion object {
        private const val CORE_HEALTH_TIMEOUT_MS = 30_000L

        @Volatile
        var pendingMasterKeyScript: String? = null
    }

    fun showServerConfigDialog(defaultEndpoint: String) {
        val input = EditText(this).apply {
            setText(defaultEndpoint)
            setSelection(defaultEndpoint.length)
        }

        AlertDialog.Builder(this)
            .setTitle("La Craia :: Endereço do Core")
            .setMessage("Informe o endpoint HTTP do servidor lacraia-core para carregar o Cockpit:")
            .setView(input)
            .setCancelable(false)
            .setPositiveButton("Conectar") { _, _ ->
                var url = input.text.toString().trim()
                if (url.isEmpty()) {
                    url = defaultEndpoint
                }
                if (!url.startsWith("http://") && !url.startsWith("https://")) {
                    url = "http://$url"
                }
                val prefs = getSharedPreferences("lacraia_prefs", MODE_PRIVATE)
                prefs.edit().putString("server_endpoint", url).apply()
                webView.loadUrl(url)
            }
            .setNegativeButton("Modo Local Padrão") { _, _ ->
                val prefs = getSharedPreferences("lacraia_prefs", MODE_PRIVATE)
                prefs.edit().putString("server_endpoint", defaultEndpoint).apply()
                webView.loadUrl(defaultEndpoint)
            }
            .show()
    }

    override fun onBackPressed() {
        if (webView.canGoBack()) {
            webView.goBack()
        } else {
            super.onBackPressed()
        }
    }
}
