import test from 'node:test'
import assert from 'node:assert/strict'
import {routeReport} from './route-report.mjs'

test('a TCP stream closed before authentication is not a successful login',()=>{
  const report=routeReport('tcp')
  report.status('route trace: dial: route=Tcp signalling=v4 udp4=false explicit4=false udp6=false',70)
  report.status('route trace: tcp: reverse-listening=true',71)
  report.status('route trace: reply: udp=false lan=false peer6=false',215)
  report.status('route trace: tcp: selected=outbound',220)
  report.status('Error: peer closed at 192.0.2.2:12345',5220)
  assert.deepEqual(report.failure('connect',Error('private details')),{
    route:'tcp',signalling:'v4',signal_ms:70,reverse_listener:true,reply_ms:215,
    tcp:'outbound',transport_ms:220,ok:false,stage:'login',error:'peer_closed',
  })
})

test('a missing QUIC offer remains visible on a successful hbbr fallback',()=>{
  const report=routeReport('auto')
  report.status('route trace: v4 QUIC offer timeout, retrying hello',650)
  report.status('route trace: v4 QUIC connected=false elapsed=803ms',1053)
  report.status('direct failed: direct QUIC offer not received; trying hbbr',1054)
  report.status('authenticated path=hbbr kx=1',1500)
  assert.deepEqual(report.row,{
    route:'auto',quic4_ms:803,quic4_connected:false,offer_missed:true,path:'hbbr',login_ms:1500,
  })
  assert.equal(report.failure('echo',Error('timeout')).error,'timeout')
})

test('only a final missed offer is a failure',()=>{
  const report=routeReport('direct')
  report.status('route trace: v4 QUIC offer timeout, retrying hello',600)
  report.status('Error: direct QUIC offer not received',1000)
  assert.equal(report.failure('connect',Error('runtime exited')).error,'quic_offer_missing')
})
