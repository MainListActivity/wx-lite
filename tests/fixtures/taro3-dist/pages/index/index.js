var taro = require('../../taro');
var common = require('../../common');

Page(taro.createPageConfig(function (pageInst) {
  var count = 0;

  taro.registerHandler('inc-btn', function () {
    count += 1;
    pageInst.setData({
      'root.cn.[0].cn.[0].v': common.formatCount(count)
    });
  });

  taro.registerHandler('detail-btn', function () {
    wx.navigateTo({
      url: '/pages/detail/index?id=88'
    });
  });

  taro.registerHandler('catch-box', function () {
    pageInst.setData({
      'root.cn.[0].cn.[3].cn.[0].v': 'Catch Tap Triggered'
    });
  });

  return {
    onLoad: function () {
      pageInst.setData({
        root: {
          uid: 'root',
          cn: [
            {
              uid: 'card-box',
              nn: 'view',
              cl: 'taro-card',
              cn: [
                {
                  uid: 'counter-text',
                  nn: 'text',
                  cl: 'taro-count',
                  v: common.formatCount(count)
                },
                {
                  uid: 'inc-btn',
                  nn: 'button',
                  cl: 'taro-btn',
                  cn: [
                    {
                      uid: 'inc-btn-text',
                      nn: 'text',
                      v: 'Increment'
                    }
                  ]
                },
                {
                  uid: 'detail-btn',
                  nn: 'button',
                  cl: 'taro-btn secondary',
                  cn: [
                    {
                      uid: 'detail-btn-text',
                      nn: 'text',
                      v: 'Open Detail (?id=88)'
                    }
                  ]
                },
                {
                  uid: 'catch-box',
                  nn: 'catch_view',
                  cl: 'taro-catch',
                  cn: [
                    {
                      uid: 'catch-box-text',
                      nn: 'text',
                      v: 'Catch Tap Box'
                    }
                  ]
                }
              ]
            }
          ]
        }
      });
    }
  };
}));
