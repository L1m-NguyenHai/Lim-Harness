package dev.lim.harness.mobile

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.view.View
import android.view.inputmethod.EditorInfo
import android.widget.Button
import android.widget.EditText
import android.widget.TextView

/** Asks for the company server's address. Also reached with "Change server". */
class ServerActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_server)
        fitScreen(findViewById(R.id.root))

        val address = findViewById<EditText>(R.id.address)
        val current = Server.saved(this)
        if (current != null) {
            findViewById<View>(R.id.note).visibility = View.VISIBLE
            if (savedInstanceState == null) address.setText(current)
        }
        address.setOnEditorActionListener { _, action, _ ->
            // IME_NULL: the Enter key of a hardware keyboard.
            val go = action == EditorInfo.IME_ACTION_GO || action == EditorInfo.IME_NULL
            if (go) submit(address)
            go
        }
        findViewById<Button>(R.id.go).setOnClickListener { submit(address) }
    }

    private fun submit(address: EditText) {
        when (val result = ServerAddress.parse(address.text.toString())) {
            is ServerAddress.Result.Ok -> {
                Server.save(this, result.origin)
                // A new task: the old server's page is closed with everything it held.
                startActivity(
                    Intent(this, MainActivity::class.java)
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK),
                )
            }
            is ServerAddress.Result.Bad -> {
                val problem = findViewById<TextView>(R.id.problem)
                problem.setText(
                    when (result.problem) {
                        ServerAddress.Problem.EMPTY -> R.string.address_empty
                        ServerAddress.Problem.NOT_HTTPS -> R.string.address_not_https
                        ServerAddress.Problem.CREDENTIALS -> R.string.address_credentials
                        ServerAddress.Problem.INVALID -> R.string.address_invalid
                    },
                )
                problem.visibility = View.VISIBLE
                address.requestFocus()
            }
        }
    }
}
