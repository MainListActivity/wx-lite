App({
  globalData: {
    appName: 'Native Fixture',
    version: '1.0.0'
  },
  onLaunch(options) {
    console.log('Native App launched', options && options.path);
  }
});
