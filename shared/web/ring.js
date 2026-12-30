// Convert the ring's linear RGB values to display brightness once.
const ringChannels = Array.from({ length: 256 }, (_, v) => Math.round(Math.sqrt(v / 255) * 255));

function bindRing(container, glow) {
  const dots = [];
  const previous = [];
  return function drawRing(frame) {
    if (dots.length !== frame.length) {
      for (const dot of dots) dot.remove();
      dots.length = previous.length = 0;
      for (let i = 0; i < frame.length; i++) {
        const dot = document.createElement('i');
        const angle = (i * 2 * Math.PI) / frame.length;
        dot.style.left = 50 + 41 * Math.sin(angle) + '%';
        dot.style.top = 50 - 41 * Math.cos(angle) + '%';
        container.append(dot);
        dots.push(dot);
      }
    }
    frame.forEach(([r, g, b], i) => {
      const dot = dots[i];
      const rgb = [ringChannels[r], ringChannels[g], ringChannels[b]].join(',');
      if (previous[i] === rgb) return;
      previous[i] = rgb;
      const dark = rgb === '0,0,0';
      dot.style.background = dark ? '' : 'rgb(' + rgb + ')';
      dot.style.boxShadow = dark ? '' : '0 0 ' + glow + 'px rgba(' + rgb + ',.6)';
    });
  };
}
