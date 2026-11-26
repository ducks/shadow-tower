const assert = require('node:assert/strict');
const MapCamera = require('../web/map-camera.js');
const near = (a,b) => assert.ok(Math.abs(a-b)<1e-8, `${a} != ${b}`);
const c = new MapCamera(45.59,-122.6);
const point = [45.596537,-122.600062];
const projected = c.project(...point,1000,600);
c.unproject(...projected,1000,600).forEach((v,i)=>near(v,point[i]));
for (const factor of [0.2,0.001,1e8,0.7]) {
  const anchor = c.unproject(230,430,1000,600);
  c.zoom(factor,230,430,1000,600);
  c.unproject(230,430,1000,600).forEach((v,i)=>near(v,anchor[i]));
  assert.ok(c.radius>=0.05 && c.radius<=200);
}
let before=c.project(...point,1000,600);
c.pan(120,-50,1000,600);
let after=c.project(...point,1000,600);
near(after[0]-before[0],120);near(after[1]-before[1],-50);
// Pinch: zoom about old centroid, then move it to the new centroid.
const held=c.unproject(500,300,1000,600);
c.zoom(0.5,500,300,1000,600);c.pan(20,10,1000,600);
c.unproject(520,310,1000,600).forEach((v,i)=>near(v,held[i]));
const points=[[45.596537,-122.600062],[45.580515,-122.583901],[45.595155,-122.62151]];
c.fit(points);
for(const p of points){const [x,y]=c.project(...p,400,700);assert.ok(x>0 && x<400 && y>0 && y<700);}
console.log('PASS: projection, cursor-anchored zoom, limits, drag, pinch and airport fit');
