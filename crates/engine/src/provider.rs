//! OpenAI 兼容接口（`/chat/completions`），本地的 Ollama、LM Studio、vLLM 也走这里。

use std::time::Duration;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Provider {
    /// 如 `https://api.openai.com/v1`、`http://localhost:11434/v1`。
    pub base_url: String,
    pub model: String,
    /// 本地服务可以留空。不随配置明文落盘，见桌面端 `config`。
    #[serde(skip)]
    pub api_key: String,
    pub temperature: Option<f32>,
    /// 同时进行的请求数。
    pub concurrency: usize,
    pub timeout_secs: u64,
}

impl Default for Provider {
    fn default() -> Self {
        Provider { base_url: String::new(), model: String::new(), api_key: String::new(), temperature: Some(0.2), concurrency: 4, timeout_secs: 180 }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Failure {
    /// 没填地址或模型。
    Unconfigured,
    /// 密钥无效、余额不足、模型不存在：重试没有意义。
    Refused(String),
    /// 网络错误、限流、服务端错误：可以稍后再试。
    Temporary(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Unconfigured => f.write_str("还没有配置翻译模型"),
            Failure::Refused(m) | Failure::Temporary(m) => f.write_str(m),
        }
    }
}

impl Provider {
    pub fn configured(&self) -> bool {
        !self.base_url.trim().is_empty() && !self.model.trim().is_empty()
    }

    fn url(&self) -> String {
        let base = self.base_url.trim().trim_end_matches('/');
        if base.ends_with("/chat/completions") { base.into() } else { format!("{base}/chat/completions") }
    }

    /// 一问一答。临时故障重试两次，间隔递增。
    pub fn ask(&self, system: &str, user: &str) -> Result<String, Failure> {
        if !self.configured() {
            return Err(Failure::Unconfigured);
        }
        let mut temperature = self.temperature;
        let mut tries = 0;
        loop {
            match self.once(system, user, temperature) {
                // 有的模型只接受默认温度。
                Err(Failure::Refused(m)) if temperature.is_some() && m.contains("temperature") => temperature = None,
                Err(Failure::Temporary(m)) if tries < 2 => {
                    tries += 1;
                    tracing::warn!("翻译请求失败，第 {tries} 次重试：{m}");
                    std::thread::sleep(Duration::from_millis(800 << tries));
                }
                r => return r,
            }
        }
    }

    fn once(&self, system: &str, user: &str, temperature: Option<f32>) -> Result<String, Failure> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(self.timeout_secs.max(5))))
            .timeout_connect(Some(Duration::from_secs(10)))
            .http_status_as_error(false)
            .build()
            .into();
        let mut body = serde_json::json!({
            "model": self.model.trim(),
            "messages": [{ "role": "system", "content": system }, { "role": "user", "content": user }],
            "stream": false,
        });
        if let Some(t) = temperature {
            body["temperature"] = serde_json::json!((f64::from(t) * 100.0).round() / 100.0);
        }
        let mut req = agent.post(self.url()).header("Content-Type", "application/json");
        if !self.api_key.trim().is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.api_key.trim()));
        }
        let mut res = req.send(body.to_string()).map_err(|e| match e {
            ureq::Error::BadUri(_) | ureq::Error::Http(_) => Failure::Refused(format!("接口地址无效：{}", self.base_url)),
            e => Failure::Temporary(format!("连不上翻译接口：{e}")),
        })?;
        let status = res.status().as_u16();
        let text = res.body_mut().read_to_string().map_err(|e| Failure::Temporary(format!("读取回答失败：{e}")))?;
        let json: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
        if status != 200 {
            let detail = json.pointer("/error/message").or_else(|| json.get("error")).and_then(|v| v.as_str()).unwrap_or(text.trim());
            let detail: String = detail.chars().take(200).collect();
            let message = format!("接口返回 {status}：{detail}");
            return Err(if status == 429 || status == 408 || status >= 500 { Failure::Temporary(message) } else { Failure::Refused(message) });
        }
        json.pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .ok_or_else(|| Failure::Refused("接口的回答里没有内容，可能不是 OpenAI 兼容格式".into()))
    }
}
