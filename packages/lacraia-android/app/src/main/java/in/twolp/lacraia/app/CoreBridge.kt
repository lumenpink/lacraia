package `in`.twolp.lacraia.app

import android.content.Context
import java.security.SecureRandom

/**
 * Ponte JNI para o core Rust embarcado (crate `lacraia-jni`, ticket #91).
 *
 * Nenhuma lógica de produto aqui: start/stop/status delegam para o
 * bootstrap compartilhado da lib do core, o mesmo caminho do servidor.
 */
object CoreBridge {

    const val CORE_PORT = 2011

    init {
        System.loadLibrary("lacraia_jni")
    }

    /** Sobe o core. Retorna a porta real, ou -1 em erro. Bloqueante: chamar fora da main thread. */
    external fun nativeStart(filesDir: String, cacheDir: String, port: Int, masterKey: String): Int

    /** Encerra o core (graceful). Bloqueante: chamar fora da main thread. */
    external fun nativeStop()

    /** 1 = rodando, 0 = parado. */
    external fun nativeStatus(): Int

    fun isRunning(): Boolean = nativeStatus() == 1
}

/**
 * Chave master automatizada do standalone (decisão da Lumen, 2026-12-13):
 * o app gera uma chave aleatória na primeira execução, guarda em
 * SharedPreferences privadas do app e a injeta no cockpit — a usuária
 * não digita nada. A chave nunca vai para log, asset ou intent.
 */
object CoreKeyStore {

    private const val PREFS = "lacraia_core_private"
    private const val KEY = "master_key"

    fun getOrCreate(context: Context): String {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        prefs.getString(KEY, null)?.let { if (it.isNotBlank()) return it }

        val bytes = ByteArray(32)
        SecureRandom().nextBytes(bytes)
        val generated = "mst_" + bytes.joinToString("") { "%02x".format(it) }
        prefs.edit().putString(KEY, generated).apply()
        return generated
    }
}
