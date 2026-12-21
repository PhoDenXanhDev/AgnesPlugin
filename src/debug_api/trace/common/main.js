const refresh = async () => {
  const status = document.getElementById("status");
  if (!document.getElementById("panel-dialogs").hidden) refreshDialogTrace();
  try {
    const response = await authFetch("/html/data", { cache: "no-store" });
    if (!response.ok) throw new Error(`HTTP ${response.status}`);
    const data = await response.json();
    renderActiveDialogs(data.active_dialogs);
    latestEvents = data.events;
    populateSources(data.events);
    renderRows(document.getElementById("requests"), data.events, "request");
    renderRows(document.getElementById("responses"), data.events, "response");
    renderCrypto(document.getElementById("crypto"), data.events);
    renderTraceStats(data.stats);
    if (selectedId !== null) renderDetails(selectedId, data.events);
    else if (selectedCryptoId !== null) renderCryptoDetails(selectedCryptoId, data.events);
    status.textContent = `Updating · ${data.events.length} events`;
  } catch (error) {
    status.textContent = `Cannot load the trace: ${error.message}`;
  }
};
selectTab(initialTab());
startSession();
