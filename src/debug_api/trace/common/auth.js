let pollTimer = null;
let hintTimer = null;
let otpRetryAt = 0;
let webhookConfigured = true;
let reauthenticating = false;
const gate = document.getElementById("gate");
const loginStatus = document.getElementById("login-status");
const otpInput = document.getElementById("otp-input");
const stopPolling = () => {
  if (pollTimer !== null) {
    window.clearInterval(pollTimer);
    pollTimer = null;
  }
};
const stopHintTimer = () => {
  if (hintTimer !== null) {
    window.clearInterval(hintTimer);
    hintTimer = null;
  }
};
const setLoginStatus = (text, error) => {
  loginStatus.className = error ? "status error" : "status";
  loginStatus.textContent = text;
};
const formatSeconds = (total) =>
  `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
const updateOtpHint = () => {
  const button = document.getElementById("otp-request");
  const hint = document.getElementById("otp-hint");
  if (!webhookConfigured) {
    button.disabled = true;
    hint.textContent = "config.json has no valid discord_webhook, so no OTP can be sent.";
    return;
  }
  const left = Math.ceil((otpRetryAt - Date.now()) / 1000);
  if (left > 0) {
    button.disabled = true;
    hint.textContent =
      `An OTP was sent to Discord and is valid for ${formatSeconds(left)}. ` +
      "A new code can only be sent once this one expires or is used.";
  } else {
    button.disabled = false;
    hint.textContent = "";
  }
};
const setGate = ({ title, message, login, error, retry }) => {
  stopPolling();
  document.body.classList.add("locked");
  gate.hidden = false;
  document.getElementById("gate-title").textContent = title;
  const box = document.getElementById("gate-message");
  box.textContent = message || "";
  box.className = error ? "warn" : "";
  document.getElementById("gate-login").hidden = !login;
  document.getElementById("gate-retry").hidden = !retry;
  document.getElementById("logout").hidden = true;
  document.getElementById("status").textContent = title;
};
const showLogin = (info) => {
  webhookConfigured = Boolean(info.webhook_configured);
  otpRetryAt = info.otp && info.otp.active ? Date.now() + info.otp.retry_after_secs * 1000 : 0;
  setGate({
    title: "Sign-in required",
    message: "The OTP is only sent through the Discord webhook set in config.json.",
    login: true,
  });
  setLoginStatus("");
  updateOtpHint();
  if (hintTimer === null) hintTimer = window.setInterval(updateOtpHint, 1000);
  otpInput.focus();
};
const handleDenied = (info) => {
  stopHintTimer();
  if (info.reason === "banned") {
    setGate({ title: "This IP is temporarily locked", message: info.error, error: true, retry: true });
  } else {
    setGate({ title: "Refused", message: info.error || "Unknown reason.", error: true, retry: true });
  }
};
const unlock = (info) => {
  stopHintTimer();
  document.body.classList.remove("locked");
  gate.hidden = true;
  document.getElementById("logout").hidden = !info.secure;
  refresh();
  pollTimer = window.setInterval(refresh, 1500);
};
const startSession = async () => {
  setGate({ title: "Checking session…" });
  let info;
  try {
    const response = await fetch("/html/session", { cache: "no-store" });
    info = await response.json();
    if (!response.ok) {
      handleDenied(info);
      return;
    }
  } catch (error) {
    setGate({ title: "Cannot reach the backend", message: error.message, error: true, retry: true });
    return;
  }
  if (info.authenticated) unlock(info);
  else showLogin(info);
};
const authFetch = async (path, options = {}) => {
  const response = await fetch(path, options);
  if (response.status === 401 || response.status === 403) {
    try {
      const info = await response.clone().json();
      if (info && info.reason === "banned") {
        handleDenied(info);
      } else if (
        info &&
        (info.reason === "session_required" || info.reason === "session_expired") &&
        !reauthenticating
      ) {
        reauthenticating = true;
        startSession().finally(() => {
          reauthenticating = false;
        });
      }
    } catch (error) {
    }
  }
  return response;
};
const postJson = (path, body) =>
  fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body || {}),
  });

document.getElementById("otp-request").addEventListener("click", async () => {
  document.getElementById("otp-request").disabled = true;
  setLoginStatus("Sending the code to Discord…");
  try {
    const response = await postJson("/html/otp/request");
    const data = await response.json();
    if (response.ok) {
      otpRetryAt = Date.now() + data.expires_in_secs * 1000;
      setLoginStatus("Code sent to Discord. Enter it below.");
      otpInput.focus();
    } else if (response.status === 429) {
      otpRetryAt = Date.now() + data.retry_after_secs * 1000;
      setLoginStatus("A valid OTP already exists: check Discord.");
    } else if (data.reason === "banned") {
      handleDenied(data);
      return;
    } else {
      setLoginStatus(data.error || `HTTP ${response.status}`, true);
    }
  } catch (error) {
    setLoginStatus(`Error: ${error.message}`, true);
  }
  updateOtpHint();
});
document.getElementById("otp-form").addEventListener("submit", async (event) => {
  event.preventDefault();
  const code = otpInput.value.trim();
  if (!/^[0-9]{6}$/.test(code)) {
    setLoginStatus("The OTP is exactly 6 digits.", true);
    return;
  }
  const submit = document.getElementById("otp-submit");
  submit.disabled = true;
  try {
    const response = await postJson("/html/otp/verify", { code });
    const data = await response.json();
    if (response.ok) {
      otpInput.value = "";
      await startSession();
      return;
    }
    if (data.reason === "banned") {
      handleDenied(data);
      return;
    }
    if (data.reason === "otp_wrong") {
      if (data.otp_invalidated) otpRetryAt = 0;
      setLoginStatus(
        `Wrong OTP. ${data.attempts_left} more wrong tries before this IP is locked for 5 minutes.` +
        (data.otp_invalidated ? " This code was revoked after too many wrong tries; send a new one." : ""),
        true,
      );
    } else {
      if (data.reason === "otp_none") otpRetryAt = 0;
      setLoginStatus(data.error || `HTTP ${response.status}`, true);
    }
    updateOtpHint();
  } catch (error) {
    setLoginStatus(`Error: ${error.message}`, true);
  } finally {
    submit.disabled = false;
  }
});
document.getElementById("gate-retry").addEventListener("click", startSession);
document.getElementById("logout").addEventListener("click", async () => {
  try {
    await postJson("/html/logout");
  } catch (error) {
  }
  await startSession();
});
