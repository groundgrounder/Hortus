// SPDX-License-Identifier: AGPL-3.0-only
package io.github.groundgrounder.hortus.agent

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import io.github.groundgrounder.hortus.core.settings.ConfigJson
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow
import java.io.File
import java.io.FileOutputStream
import java.nio.file.Files
import java.nio.file.StandardCopyOption.ATOMIC_MOVE
import java.nio.file.StandardCopyOption.REPLACE_EXISTING
import java.nio.file.attribute.PosixFilePermissions
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

internal class AgentFailure(val code: String) : Exception(code)

internal interface AgentApiSecretStore {
    fun get(profileId: String): String?
    fun set(profileId: String, key: String?)
}

internal class InMemoryAgentApiSecretStore : AgentApiSecretStore {
    private val values = mutableMapOf<String, String>()

    @Synchronized
    override fun get(profileId: String) = values[profileId]

    @Synchronized
    override fun set(profileId: String, key: String?) {
        if (key.isNullOrEmpty()) values.remove(profileId) else values[profileId] = key
    }
}

private const val KEY_ALIAS = "hortus_api_keys_v1"
private const val AES_GCM = "AES/GCM/NoPadding"

internal class KeystoreAgentApiSecretStore(config: File) : AgentApiSecretStore {
    private val file = File(config, "api-keys.enc")
    private val storage = EncryptedAgentApiSecretStore(file, ::masterKey)

    override fun get(profileId: String) = storage.get(profileId)

    override fun set(profileId: String, key: String?) = storage.set(profileId, key)

    private fun masterKey(create: Boolean): SecretKey {
        val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (store.getKey(KEY_ALIAS, null) as? SecretKey)?.let { return it }
        if (!create) throw AgentFailure("agent.key_unavailable")
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").apply {
            init(
                KeyGenParameterSpec.Builder(
                    KEY_ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
                ).setKeySize(256)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .build(),
            )
        }.generateKey()
    }
}

internal class EncryptedAgentApiSecretStore(
    private val file: File,
    private val keyProvider: (create: Boolean) -> SecretKey,
) : AgentApiSecretStore {
    @Synchronized
    override fun get(profileId: String) = read()[profileId]

    @Synchronized
    override fun set(profileId: String, key: String?) {
        val entries = read()
        val replacement = key?.takeIf(String::isNotEmpty)
        if (entries[profileId] == replacement) return
        if (replacement == null) entries.remove(profileId) else entries[profileId] = replacement
        val cipher = cipher(Cipher.ENCRYPT_MODE, !file.exists())
        val bytes = ConfigJson.write(entries).encodeToByteArray()
        val sealed = try {
            val nonce = cipher.iv
            check(nonce.size == NONCE_BYTES)
            byteArrayOf(VERSION) + nonce + cipher.doFinal(bytes)
        } catch (_: Exception) {
            throw AgentFailure("agent.key_unavailable")
        } finally {
            bytes.fill(0)
        }
        try {
            writePrivateFile(file, sealed)
        } catch (_: Exception) {
            throw AgentFailure("agent.key_write_failed")
        }
    }

    private fun read(): MutableMap<String, String> {
        val sealed = try {
            if (Files.notExists(file.toPath())) return mutableMapOf()
            file.readBytes()
        } catch (_: Exception) {
            throw AgentFailure("agent.key_unavailable")
        }
        if (sealed.size < 1 + NONCE_BYTES + TAG_BYTES || sealed[0] != VERSION) {
            throw AgentFailure("agent.key_corrupt")
        }
        val cipher = cipher(Cipher.DECRYPT_MODE, false, sealed.copyOfRange(1, 1 + NONCE_BYTES))
        val bytes = try {
            cipher.doFinal(sealed, 1 + NONCE_BYTES, sealed.size - 1 - NONCE_BYTES)
        } catch (_: Exception) {
            throw AgentFailure("agent.key_corrupt")
        }
        return try {
            ConfigJson.read(bytes.decodeToString(throwOnInvalidSequence = true))
                .mapValuesTo(mutableMapOf()) { (_, value) -> value as String }
        } catch (_: Exception) {
            throw AgentFailure("agent.key_corrupt")
        } finally {
            bytes.fill(0)
        }
    }

    private fun cipher(mode: Int, create: Boolean, nonce: ByteArray? = null): Cipher = try {
        val key = keyProvider(create)
        Cipher.getInstance(AES_GCM).apply {
            if (nonce == null) init(mode, key) else init(mode, key, GCMParameterSpec(TAG_BYTES * 8, nonce))
            updateAAD(byteArrayOf(VERSION))
        }
    } catch (_: Exception) {
        throw AgentFailure("agent.key_unavailable")
    }

    private companion object {
        const val VERSION: Byte = 1
        const val NONCE_BYTES = 12
        const val TAG_BYTES = 16
    }
}

internal class AgentModelCache(config: File) {
    private val file = File(config, "api-model-cache.json")
    private val _revision = MutableStateFlow(0L)
    val revision = _revision.asStateFlow()

    @Synchronized
    fun get(endpoint: String): List<String> = read()[endpoint].orEmpty()

    @Synchronized
    fun put(endpoint: String, models: List<String>) {
        val entries = read().toMutableMap()
        entries[endpoint] = models.distinct()
        try {
            writePrivateFile(file, ConfigJson.write(entries).encodeToByteArray())
            _revision.value++
        } catch (_: Exception) {
            throw AgentFailure("agent.cache_write_failed")
        }
    }

    private fun read(): Map<String, List<String>> = runCatching {
        ConfigJson.read(file.readText()).mapValues { (_, entry) ->
            (entry as List<*>).map { it as String }
        }
    }.getOrDefault(emptyMap())
}

private fun writePrivateFile(file: File, contents: ByteArray) {
    val parent = checkNotNull(file.parentFile).toPath()
    Files.createDirectories(parent)
    val mode = PosixFilePermissions.asFileAttribute(PosixFilePermissions.fromString("rw-------"))
    val staging = Files.createTempFile(parent, ".agent-", ".tmp", mode)
    try {
        FileOutputStream(staging.toFile()).use {
            it.write(contents)
            it.fd.sync()
        }
        Files.move(staging, file.toPath(), ATOMIC_MOVE, REPLACE_EXISTING)
    } finally {
        Files.deleteIfExists(staging)
    }
}
