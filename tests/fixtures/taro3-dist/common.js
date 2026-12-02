// Taro 3 common utilities shared across pages
var state = {
  prefix: 'Count: '
};

function formatCount(n) {
  return state.prefix + String(n);
}

module.exports = {
  state: state,
  formatCount: formatCount
};
