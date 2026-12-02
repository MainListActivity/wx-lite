// Taro 3 MiniProgram runtime adapter
var eventHandlers = {};

function createReactApp(config) {
  return Object.assign({
    globalData: {},
    onLaunch: function () {},
    onShow: function () {}
  }, config || {});
}

function registerHandler(uid, fn) {
  eventHandlers[uid] = fn;
}

function createPageConfig(factory) {
  return {
    data: {
      root: {
        uid: 'root',
        cn: []
      }
    },
    onLoad: function (options) {
      this._taroPage = factory(this, options || {});
      if (this._taroPage && typeof this._taroPage.onLoad === 'function') {
        this._taroPage.onLoad(options || {});
      }
    },
    onShow: function () {
      if (this._taroPage && typeof this._taroPage.onShow === 'function') {
        this._taroPage.onShow();
      }
    },
    eh: function (event) {
      var targetId = (event && event.currentTarget && event.currentTarget.id) ||
        (event && event.target && event.target.id) || '';
      var handler = eventHandlers[targetId];
      if (typeof handler === 'function') {
        handler.call(this, event);
      }
    }
  };
}

module.exports = {
  createReactApp: createReactApp,
  createPageConfig: createPageConfig,
  registerHandler: registerHandler
};
