require('./runtime');
require('./common');
var taro = require('./taro');

App(taro.createReactApp({
  globalData: {
    framework: 'taro3',
    counter: 0
  },
  onLaunch: function (options) {
    console.log('Taro3 App launched', options && options.path);
  }
}));
