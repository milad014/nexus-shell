use serde_json::{Value, json};
use std::{
    env,
    io::Write,
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

#[derive(Clone, Copy)]
enum Provider {
    Ollama,
    OpenAi,
}

fn provider(name: &str) -> Result<Provider, String> {
    match name {
        "ollama" => Ok(Provider::Ollama),
        "openai" | "openai-compatible" => Ok(Provider::OpenAi),
        _ => Err(format!(
            "Unsupported provider '{name}'. Use ollama or openai."
        )),
    }
}

fn base_url(provider: Provider) -> String {
    let (key, fallback) = match provider {
        Provider::Ollama => ("MILI_OLLAMA_URL", "http://127.0.0.1:11434"),
        Provider::OpenAi => ("MILI_OPENAI_BASE_URL", "https://api.openai.com/v1"),
    };
    env::var(key)
        .unwrap_or_else(|_| fallback.into())
        .trim_end_matches('/')
        .to_owned()
}

fn curl_config_value(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

fn request(provider: Provider, endpoint: &str, body: Option<&Value>) -> Result<Value, String> {
    request_cancellable(provider, endpoint, body, None)
}

fn request_cancellable(
    provider: Provider,
    endpoint: &str,
    body: Option<&Value>,
    cancelled: Option<&AtomicBool>,
) -> Result<Value, String> {
    let url = format!("{}{endpoint}", base_url(provider));
    let mut config =
        String::from("silent\nshow-error\nfail-with-body\nmax-time = 180\nconnect-timeout = 5\n");
    config.push_str(&format!("url = \"{}\"\n", curl_config_value(&url)));
    config.push_str("header = \"Content-Type: application/json\"\n");
    if let Some(body) = body {
        config.push_str("request = \"POST\"\n");
        config.push_str(&format!(
            "data-binary = \"{}\"\n",
            curl_config_value(&body.to_string())
        ));
    }
    if matches!(provider, Provider::OpenAi) {
        let key = env::var("MILI_OPENAI_API_KEY").map_err(|_| {
            "MILI_OPENAI_API_KEY is not set; API credentials are never read from CLI arguments"
                .to_string()
        })?;
        if key.contains(['\n', '\r', '"']) {
            return Err("MILI_OPENAI_API_KEY contains unsupported control characters".into());
        }
        config.push_str(&format!(
            "header = \"Authorization: Bearer {}\"\n",
            curl_config_value(&key)
        ));
    }
    let mut child = Command::new("curl")
        .args(["--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("Could not start curl: {error}"))?;
    child
        .stdin
        .take()
        .ok_or("Could not open curl stdin")?
        .write_all(config.as_bytes())
        .map_err(|error| format!("Could not write curl configuration: {error}"))?;
    let output = wait_for_request(child, cancelled)?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let body = String::from_utf8_lossy(&output.stdout);
        return Err(format!(
            "Provider request failed ({}): {} {}",
            output.status,
            detail.trim(),
            body.chars().take(1000).collect::<String>()
        ));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("Provider returned invalid JSON: {error}"))
}

fn wait_for_request(
    mut child: Child,
    cancelled: Option<&AtomicBool>,
) -> Result<std::process::Output, String> {
    loop {
        if cancelled.is_some_and(|flag| flag.load(Ordering::SeqCst)) {
            let _ = child.kill();
            let _ = child.wait_with_output();
            return Err("request cancelled".into());
        }
        match child.try_wait() {
            Ok(Some(_)) => {
                return child
                    .wait_with_output()
                    .map_err(|error| format!("Could not read curl response: {error}"));
            }
            Ok(None) => thread::sleep(Duration::from_millis(40)),
            Err(error) => return Err(format!("Could not inspect curl process: {error}")),
        }
    }
}

pub fn models(name: &str) -> Result<Value, String> {
    let provider = provider(name)?;
    match provider {
        Provider::Ollama => request(provider, "/api/tags", None),
        Provider::OpenAi => request(provider, "/models", None),
    }
}

pub fn chat(name: &str, model: &str, prompt: &str, system: Option<&str>) -> Result<Value, String> {
    chat_cancellable(name, model, prompt, system, None)
}

pub fn chat_cancellable(
    name: &str,
    model: &str,
    prompt: &str,
    system: Option<&str>,
    cancelled: Option<&AtomicBool>,
) -> Result<Value, String> {
    if model.trim().is_empty() || prompt.trim().is_empty() {
        return Err("Both model and prompt are required".into());
    }
    if model.len() > 256 || prompt.len() > 64 * 1024 {
        return Err("Model name or prompt exceeds the supported size".into());
    }
    let provider = provider(name)?;
    let value = match provider {
        Provider::Ollama => {
            let mut messages = Vec::new();
            if let Some(system) = system.filter(|s| !s.trim().is_empty()) {
                messages.push(json!({"role":"system","content":system}));
            }
            messages.push(json!({"role":"user","content":prompt}));
            request_cancellable(
                provider,
                "/api/chat",
                Some(&json!({"model":model,"messages":messages,"stream":false})),
                cancelled,
            )?
        }
        Provider::OpenAi => {
            let mut messages = Vec::new();
            if let Some(system) = system.filter(|s| !s.trim().is_empty()) {
                messages.push(json!({"role":"system","content":system}));
            }
            messages.push(json!({"role":"user","content":prompt}));
            request_cancellable(
                provider,
                "/chat/completions",
                Some(&json!({"model":model,"messages":messages,"stream":false})),
                cancelled,
            )?
        }
    };
    let content = match provider {
        Provider::Ollama => value.pointer("/message/content").and_then(Value::as_str),
        Provider::OpenAi => value
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str),
    }
    .ok_or_else(|| format!("Provider response did not contain message content: {value}"))?;
    if content.trim().is_empty() {
        return Err("Provider returned an empty assistant message; use an instruction-tuned chat model rather than a base/completion-only model".into());
    }
    crate::agent_manager::audit_action(
        "llm.chat",
        None,
        &json!({"provider":name,"model":model,"outcome":"success"}),
    );
    Ok(json!({"provider":name,"model":model,"content":content,"raw":value}))
}

pub fn embed_ollama(model: &str, input: &str) -> Result<Vec<f32>, String> {
    let mut vectors = embed_ollama_batch(model, &[input.to_owned()])?;
    vectors
        .pop()
        .ok_or_else(|| "Ollama returned no embedding".into())
}

pub fn embed_ollama_batch(model: &str, inputs: &[String]) -> Result<Vec<Vec<f32>>, String> {
    if inputs.is_empty() {
        return Ok(Vec::new());
    }
    let value = request(
        Provider::Ollama,
        "/api/embed",
        Some(&json!({"model":model,"input":inputs})),
    )?;
    let vectors = value
        .pointer("/embeddings")
        .and_then(Value::as_array)
        .ok_or("Ollama embedding response is missing embeddings")?;
    vectors
        .iter()
        .map(|vector| {
            vector
                .as_array()
                .ok_or("Invalid embedding vector")?
                .iter()
                .map(|value| {
                    value
                        .as_f64()
                        .map(|v| v as f32)
                        .ok_or_else(|| "Invalid embedding value".into())
                })
                .collect()
        })
        .collect()
}
