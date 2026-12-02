Page({
  data: {
    tag: ''
  },
  onLoad(options) {
    this.setData({
      tag: (options && options.tag) || 'default'
    });
  }
});
