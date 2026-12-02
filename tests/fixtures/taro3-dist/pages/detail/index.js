var taro = require('../../taro');

Page(taro.createPageConfig(function (pageInst) {
  taro.registerHandler('back-btn', function () {
    wx.navigateBack({ delta: 1 });
  });

  return {
    onLoad: function (options) {
      var id = (options && options.id) || '';
      pageInst.setData({
        root: {
          uid: 'detail-root',
          cn: [
            {
              uid: 'detail-card',
              nn: 'view',
              cl: 'taro-card',
              cn: [
                {
                  uid: 'detail-title',
                  nn: 'text',
                  cl: 'taro-detail-title',
                  v: 'Detail Page ID: ' + id
                },
                {
                  uid: 'back-btn',
                  nn: 'button',
                  cl: 'taro-btn secondary',
                  cn: [
                    {
                      uid: 'back-btn-text',
                      nn: 'text',
                      v: 'Go Back'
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
