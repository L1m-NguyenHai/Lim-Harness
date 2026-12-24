package dev.lim.harness.mobile

import java.net.IDN
import java.util.Locale

/**
 * Turns what a person typed into the server's origin, `https://host` or `https://host:port`.
 *
 * The web client is always served at `/`, so a pasted path, query or fragment is dropped. A host
 * the browser engine would read in another way (`010.0.0.1`, `10.1`) is refused: the origin shown
 * must be the origin opened. IPv6 addresses are refused for the same reason; use a name.
 */
object ServerAddress {
    enum class Problem { EMPTY, NOT_HTTPS, CREDENTIALS, INVALID }

    sealed interface Result {
        data class Ok(val origin: String) : Result
        data class Bad(val problem: Problem) : Result
    }

    private val SCHEME = Regex("^([A-Za-z][A-Za-z0-9+.-]*)://")
    private val LABEL = Regex("[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?")
    private val PORT = Regex("[0-9]{1,5}")
    private val OCTET = Regex("0|[1-9][0-9]{0,2}")
    private val NUMBER = Regex("[0-9]+|0x[0-9a-f]*")

    fun parse(input: String): Result {
        val text = input.trim()
        if (text.isEmpty()) return Result.Bad(Problem.EMPTY)
        val scheme = SCHEME.find(text)
        if (scheme != null && !scheme.groupValues[1].equals("https", ignoreCase = true)) {
            return Result.Bad(Problem.NOT_HTTPS)
        }
        val authority = text.substring(scheme?.value?.length ?: 0).takeWhile { it !in "/?#\\" }
        if ('@' in authority) return Result.Bad(Problem.CREDENTIALS)

        val colon = authority.lastIndexOf(':')
        val port = if (colon < 0) {
            443
        } else {
            val digits = authority.substring(colon + 1)
            if (!PORT.matches(digits)) return Result.Bad(Problem.INVALID)
            digits.toInt()
        }
        if (port !in 1..65535) return Result.Bad(Problem.INVALID)

        val host = host(if (colon < 0) authority else authority.substring(0, colon))
            ?: return Result.Bad(Problem.INVALID)
        return Result.Ok(if (port == 443) "https://$host" else "https://$host:$port")
    }

    /** Whether [url] is on exactly [origin]: same scheme, host and port. */
    fun sameOrigin(origin: String, url: String): Boolean =
        url.startsWith("https://", ignoreCase = true) && parse(url) == Result.Ok(origin)

    private fun host(typed: String): String? {
        val lower = typed.lowercase(Locale.ROOT)
        val host = if (lower.all { it.code < 128 }) {
            lower
        } else {
            try {
                IDN.toASCII(lower).lowercase(Locale.ROOT)
            } catch (_: IllegalArgumentException) {
                return null
            }
        }
        val labels = host.split('.')
        if (host.length > 253 || !labels.all { LABEL.matches(it) }) return null
        val address = NUMBER.matches(labels.last())
        if (address && !(labels.size == 4 && labels.all { OCTET.matches(it) && it.toInt() <= 255 })) return null
        return host
    }
}
