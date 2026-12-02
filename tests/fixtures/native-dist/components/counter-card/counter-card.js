Component({
  properties: {
    title: {
      type: String,
      value: 'Counter'
    },
    count: {
      type: Number,
      value: 0
    }
  },
  data: {
    clicks: 0
  },
  methods: {
    onIncTap() {
      this.setData({ clicks: this.data.clicks + 1 });
      this.triggerEvent('inc', { delta: 1 });
    }
  }
});
