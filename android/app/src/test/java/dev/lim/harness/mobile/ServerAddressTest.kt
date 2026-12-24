package dev.lim.harness.mobile

import dev.lim.harness.mobile.ServerAddress.Problem
import dev.lim.harness.mobile.ServerAddress.Result
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ServerAddressTest {
    private fun ok(input: String, origin: String) = assertEquals(input, Result.Ok(origin), ServerAddress.parse(input))

    private fun bad(problem: Problem, vararg inputs: String) =
        inputs.forEach { assertEquals(it, Result.Bad(problem), ServerAddress.parse(it)) }

    @Test
    fun `a bare host gets https`() {
        ok("ai.example.com", "https://ai.example.com")
        ok("  ai.example.com\n", "https://ai.example.com")
        ok("server", "https://server")
        ok("ai.example.com:8443", "https://ai.example.com:8443")
        ok("192.168.1.20:8443", "https://192.168.1.20:8443")
    }

    @Test
    fun `the origin is normalised`() {
        ok("HTTPS://AI.Example.COM", "https://ai.example.com")
        ok("https://ai.example.com:443/", "https://ai.example.com")
        ok("https://ai.example.com:08443", "https://ai.example.com:8443")
        ok("https://công-ty.vn", "https://xn--cng-ty-ixa.vn")
    }

    @Test
    fun `a path, query or fragment is dropped`() {
        ok("https://ai.example.com/chats/42?x=1#end", "https://ai.example.com")
        ok("ai.example.com/login?next=http://other.example/", "https://ai.example.com")
        ok("ai.example.com#x@y", "https://ai.example.com")
        ok("https://ai.example.com\\@other.example", "https://ai.example.com")
    }

    @Test
    fun `only https is accepted`() = bad(
        Problem.NOT_HTTPS,
        "http://ai.example.com", "HTTP://ai.example.com", "ftp://ai.example.com", "file:///etc/hosts", "content://x/y",
    )

    @Test
    fun `credentials are refused`() = bad(
        Problem.CREDENTIALS,
        "https://lan:secret@ai.example.com", "lan@ai.example.com", "https://ai.example.com@other.example/",
    )

    @Test
    fun `nothing typed`() = bad(Problem.EMPTY, "", "   ", "\n")

    @Test
    fun `what is not an address is refused`() = bad(
        Problem.INVALID,
        "https://", "https:///path", "https:/ai.example.com", "http:ai.example.com", "javascript:alert(1)",
        "ai example.com", "ai..example.com", ".example.com", "example.com.", "-ai.example.com", "ai_1.example.com",
        "ai.example.com:", "ai.example.com:0", "ai.example.com:65536", "ai.example.com:+80", "ai.example.com:port",
        "ai%2eexample.com", "[::1]", "https://[::1]:8443", "a".repeat(64) + ".example.com",
    )

    @Test
    fun `an ip address the browser would read differently is refused`() = bad(
        Problem.INVALID,
        "010.0.0.1", "10.1", "256.1.1.1", "2130706433", "0x7f.0.0.1", "0x7f000001", "1.2.3.4.5",
    )

    @Test
    fun `same origin means the same scheme, host and port`() {
        val origin = "https://ai.example.com:8443"
        assertTrue(ServerAddress.sameOrigin(origin, "https://ai.example.com:8443/"))
        assertTrue(ServerAddress.sameOrigin(origin, "https://ai.example.com:8443/a?b=c|d#e"))
        listOf(
            "http://ai.example.com:8443/",
            "https://ai.example.com/",
            "https://ai.example.com:8443.other.example/",
            "https://ai.example.com:8443@other.example/",
            "https://sub.ai.example.com:8443/",
            "ai.example.com:8443",
            "about:blank",
            "javascript:alert(1)",
            "intent://ai.example.com:8443/#Intent;scheme=https;end",
            "",
        ).forEach { assertFalse(it, ServerAddress.sameOrigin(origin, it)) }
    }
}
