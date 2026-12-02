Page({
  data: {
    count: 0,
    showTips: true,
    items: ['WeChat', 'WXML', 'WXSS']
  },
  onLoad() {
    console.log('Native index loaded');
  },
  onHandleInc(e) {
    const delta = (e && e.detail && e.detail.delta) || 1;
    this.setData({ count: this.data.count + delta });
  },
  onToggleTips() {
    this.setData({ showTips: !this.data.showTips });
  },
  onGoDetail() {
    wx.navigateTo({
      url: '/pages/detail/detail?id=42&source=native'
    });
  },
  onGoSubpkg() {
    wx.navigateTo({
      url: '/subpkg/pages/info/info?tag=subpackage'
    });
  }
});
