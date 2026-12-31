# Codex

Choose **Set up** on the Welcome page or **Settings → Providers → Codex → Sign in**. For another device, enable device code sign-in in ChatGPT security settings and enter the displayed code on the linked page. Alternatively choose **Use API key** or run `codex login` on the host.

## Discover models from a custom gateway

If your Codex instance already uses a custom gateway, open the model picker in a new session. T3 automatically checks the selected provider’s `base_url` with `/models` appended. For example, `https://gateway.example/v1` becomes `https://gateway.example/v1/models`. Native OpenAI and managed Codex accounts keep their usual model lists.

For authentication, T3 uses the variable named by the provider’s `env_key` from this instance’s [environment](./provider-secrets.md). Bearer authentication requires HTTPS.

In **Settings → Providers**, leave both catalog fields on **Automatic** to use these defaults. To use another endpoint, set **Model catalog URL** to the full URL. T3 never forwards the inherited key to a different URL. If that endpoint needs a token, set **Model catalog API key variable** to the name of an instance variable. These overrides leave the inference URL unchanged.

T3 refreshes the list during provider checks. If the gateway is temporarily unavailable, T3 keeps the last list Codex accepted. Authenticated lists expire when the provider restarts or the gateway rejects the credential. Models pinned with `-c model_catalog_json` in **Launch arguments** stay first. Turn off **Auto-discover models** to use the original configuration again.

Gateways can list models without reporting their capabilities. T3 skips models marked as lacking chat or tool support. Check that your chosen model supports the Responses API and tools before relying on it.

## Use multiple accounts

Choose **Settings → Providers → Add provider → Codex** for a second CLI login. Sign in on the host using a fresh directory.

```bash
mkdir -p ~/.codex_personal
CODEX_HOME=~/.codex_personal codex login
```

| Instance       | Config folder | Account folder      |
| -------------- | ------------- | ------------------- |
| Codex Work     | `~/.codex`    | _(leave empty)_     |
| Codex Personal | `~/.codex`    | `~/.codex_personal` |

![Settings → Providers with a Codex instance selected; its Config folder and Account folder fields are highlighted](./images/provider-instance-card.webp)

- Both instances must share the same **Config folder**. Keep the account folder fresh—don't copy your full Codex home into it.
- The second account needs file-based credential storage (`auth.json`); see [OpenAI's credential storage guide](https://learn.chatgpt.com/docs/auth#credential-storage).
- Use a separate **Config folder** (no account folder) if you want completely isolated sessions.

To switch accounts mid-thread, pick another compatible Codex instance sharing the same **Config folder** from the model picker.

## Connect a ChatGPT account

**Add provider → Codex → Connect a ChatGPT account instead** (**ChatGPT** on mobile) runs a separate copy without CLI features such as image generation, subagents and usage windows. If remote sign-in stalls, paste the full localhost redirect into the sign-in panel.

On web or desktop finish work before **Switch to Codex CLI → Switch**. Switching stops running threads and resumes from summaries. Check the CLI login first, especially on the main instance. **Switch back** reverses the choice.

## Features and options

- **Persistent** reasoning can consume limits faster. T3 Code overrides `model_reasoning_effort` when you explicitly select a level.
- For supported accounts enable image generation in new sessions with `-c features.image_generation=true` in **Launch arguments**. For audio install and enable Sound and type `$sound`.
- For MCP OAuth select **Settings → Tools → Sign in**, approve in your browser and paste the redirect into **Finish sign-in**.
- `/feedback <description>` uploads the conversation and Codex logs to OpenAI.

## OpenAI Chrome extension

Using your signed-in Chrome profile via [OpenAI's Chrome extension](https://learn.chatgpt.com/docs/chrome-extension) requires a browser connection for the Codex thread. For remote environments, forward the remote page's port or use a reachable URL—T3 Code's built-in preview browser uses its own separate session.
