// Local airport-map camera. Geographic coordinates remain independent of pixels.
(function (root) {
  class MapCamera {
    constructor(latitude, longitude, radius = 50) {
      this.latitude = latitude;
      this.longitude = longitude;
      this.referenceLatitude = latitude;
      this.radius = radius;
    }
    scale(width, height) { return Math.min(width, height) * 0.43 * 111 / this.radius; }
    longitudeScale() { return Math.cos(this.referenceLatitude * Math.PI / 180); }
    project(lat, lon, width, height) {
      const scale = this.scale(width, height);
      return [width / 2 + (lon - this.longitude) * this.longitudeScale() * scale,
              height / 2 - (lat - this.latitude) * scale];
    }
    unproject(x, y, width, height) {
      const scale = this.scale(width, height);
      return [this.latitude - (y - height / 2) / scale,
              this.longitude + (x - width / 2) / (this.longitudeScale() * scale)];
    }
    pan(dx, dy, width, height) {
      const scale = this.scale(width, height);
      this.latitude = Math.max(-85, Math.min(85, this.latitude + dy / scale));
      this.longitude = Math.max(-180, Math.min(180, this.longitude - dx / (this.longitudeScale() * scale)));
    }
    zoom(factor, x, y, width, height) {
      if (!Number.isFinite(factor) || factor <= 0) return;
      const before = this.unproject(x, y, width, height);
      this.radius = Math.max(0.05, Math.min(200, this.radius * factor));
      const after = this.unproject(x, y, width, height);
      this.latitude += before[0] - after[0];
      this.longitude += before[1] - after[1];
    }
    fit(points) {
      const lats = points.map(p => p[0]), lons = points.map(p => p[1]);
      const south = Math.min(...lats), north = Math.max(...lats);
      const west = Math.min(...lons), east = Math.max(...lons);
      this.latitude = (south + north) / 2;
      this.longitude = (west + east) / 2;
      this.radius = Math.max(0.05, Math.min(200,
        Math.max(north - south, (east - west) * this.longitudeScale()) * 111 / 2 * 1.15));
    }
  }
  if (typeof module !== 'undefined' && module.exports) module.exports = MapCamera;
  else root.MapCamera = MapCamera;
})(globalThis);
