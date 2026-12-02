// Taro 3 / Webpack runtime chunk registry shim
var g = typeof globalThis !== 'undefined' ? globalThis : window;
g.__TARO_RUNTIME__ = g.__TARO_RUNTIME__ || {
  version: '3.6.x',
  modules: {}
};

module.exports = g.__TARO_RUNTIME__;
