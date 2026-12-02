Page({
  data: {
    id: '',
    source: ''
  },
  onLoad(options) {
    this.setData({
      id: (options && options.id) || '',
      source: (options && options.source) || ''
    });
  },
  onBack() {
    wx.navigateBack({ delta: 1 });
  }
});
