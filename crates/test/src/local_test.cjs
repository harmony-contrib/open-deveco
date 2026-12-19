// Only loaded by the Hvigor process tree for one Local Test debug run.
// Preserve the SDK's generated launch configuration, including its test filter.
'use strict';
const cp = require('node:child_process');
const path = require('node:path');
const port = process.env.OPEN_DEVECO_HYPIUM_PORT;
if (port && /^\d+$/.test(port)) {
  for (const method of ['spawn', 'execFile', 'spawnSync', 'execFileSync']) {
    const launch = cp[method];
    cp[method] = function (program, args, ...options) {
      if (typeof program === 'string' && /^Previewer(?:\.exe)?$/i.test(path.basename(program))
          && Array.isArray(args) && args.includes('-ilt') && args[args.indexOf('-ilt') + 1] === 'true') {
        args = args.slice();
        const index = args.indexOf('-p');
        if (index === -1) args.push('-p', port);
        else args[index + 1] = port;
      }
      return launch.call(this, program, args, ...options);
    };
  }
  require('node:module').syncBuiltinESMExports();
}
