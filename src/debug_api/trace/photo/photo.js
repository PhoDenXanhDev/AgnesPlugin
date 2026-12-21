(() => {
  const PHOTO_MAX_BYTES = 10 * 1024 * 1024;
  const fileInput = document.getElementById("photo-file");
  const preview = document.getElementById("photo-preview");
  const injectBtn = document.getElementById("photo-inject");
  const statusEl = document.getElementById("photo-status");
  const resultBox = document.getElementById("photo-result");
  const savePathEl = document.getElementById("photo-save-path");
  const placeSelect = document.getElementById("photo-place");
  let photoDataUrl = null;
  let busy = false;

  const setPhotoStatus = (text, error) => {
    statusEl.textContent = text;
    statusEl.className = error ? "status error" : "status";
  };

  fileInput.addEventListener("change", () => {
    const file = fileInput.files && fileInput.files[0];
    photoDataUrl = null;
    preview.hidden = true;
    resultBox.hidden = true;
    injectBtn.disabled = true;
    if (!file) {
      setPhotoStatus("No picture selected.");
      return;
    }
    if (file.size > PHOTO_MAX_BYTES) {
      setPhotoStatus("Picture too large (10 MB limit).", true);
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      photoDataUrl = String(reader.result || "");
      preview.src = photoDataUrl;
      preview.hidden = false;
      injectBtn.disabled = false;
      setPhotoStatus(file.name + " · " + Math.round(file.size / 1024) + " KB — ready to inject.");
    };
    reader.onerror = () => setPhotoStatus("Cannot read the picture file.", true);
    reader.readAsDataURL(file);
  });

  injectBtn.addEventListener("click", async () => {
    if (busy || !photoDataUrl) return;
    busy = true;
    injectBtn.disabled = true;
    setPhotoStatus("Passing the picture to the game's saving…");
    try {
      const response = await authFetch("/html/photo/inject", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          image_base64: photoDataUrl,
          place: Number(placeSelect.value),
        }),
      });
      const data = await response.json().catch(() => ({}));
      if (!response.ok) {
        throw new Error(data.error || "HTTP " + response.status);
      }
      savePathEl.textContent = data.save_path || "";
      resultBox.hidden = false;
      setPhotoStatus("Picture injected — the game saved and registered it like its own screenshot.");
    } catch (error) {
      setPhotoStatus(error.message || String(error), true);
    } finally {
      busy = false;
      injectBtn.disabled = !photoDataUrl;
    }
  });
})();