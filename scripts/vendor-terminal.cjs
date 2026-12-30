// Pin packages in package-lock.json; bundle locally so terminals work offline.
const fs = require('node:fs');
fs.mkdirSync('ui/vendor', { recursive: true });
for (const [source, target] of [
  ['@xterm/xterm/lib/xterm.js', 'xterm.js'],
  ['@xterm/xterm/css/xterm.css', 'xterm.css'],
  ['@xterm/xterm/LICENSE', 'xterm.LICENSE'],
  ['@xterm/addon-fit/lib/addon-fit.js', 'addon-fit.js'],
  ['@xterm/addon-fit/LICENSE', 'addon-fit.LICENSE']
]) fs.copyFileSync(`node_modules/${source}`, `ui/vendor/${target}`);
