// Deliver ordered edges. Rust owns all gesture timing and actions.
function bindButton(button, send, failed) {
  let active = null,
    queue = Promise.resolve();
  function edge(kind) {
    queue = queue.then(() => send(kind)).catch(failed);
  }
  function down(id) {
    if (active !== null || button.disabled) return;
    active = id;
    button.classList.add('pressed');
    edge('down');
  }
  function end(id, kind) {
    if (active === null || active !== id) return;
    active = null;
    button.classList.remove('pressed');
    edge(kind);
  }
  button.onpointerdown = (e) => {
    if (!e.isPrimary || e.button !== 0) return;
    button.setPointerCapture(e.pointerId);
    down(e.pointerId);
  };
  button.onpointerup = (e) => end(e.pointerId, 'up');
  button.onlostpointercapture = button.onpointercancel = (e) => end(e.pointerId, 'cancel');
  button.onkeydown = (e) => {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      if (!e.repeat) down(e.key);
    }
  };
  button.onkeyup = (e) => end(e.key, 'up');
  button.onblur = () => end(active, 'cancel');
  button.oncontextmenu = (e) => e.preventDefault();
  button.onclick = (e) => {
    if (!e.detail && active === null) {
      down('assistive');
      end('assistive', 'up');
    }
  };
  return () => end(active, 'cancel');
}
