import test from 'node:test';
import assert from 'node:assert/strict';
import {LuauAudioMixer,STAGED_CHUNK_SLOT_BYTES,stageModules} from './worklet.mjs';
import {SharedStore} from './shared.mjs';

function kernel(throwOnStop=false) {
    const memory=new WebAssembly.Memory({initial:1});let stops=0,length=0,disposals=0;
    // Production receive() owns one imported shared store per processor lane.
    const store=new SharedStore('processor'),dispose=store.dispose.bind(store);
    store.dispose=()=>{disposals++;dispose();};
    return {
        get stops(){return stops;},
        get disposals(){return disposals;},store,
        exports:{memory,nuxie_audio_alloc:()=>128,nuxie_audio_free:()=>{},
            nuxie_audio_request(ptr,size){
                const request=JSON.parse(new TextDecoder().decode(new Uint8Array(memory.buffer,ptr,size)));
                assert.equal(request.op,'stop');stops++;
                if(throwOnStop)throw Error('destructor trapped');
                const bytes=new TextEncoder().encode('{"ok":true,"value":null}');length=bytes.length;
                new Uint8Array(memory.buffer,1024,length).set(bytes);return 1024;
            },nuxie_audio_response_len:()=>length},
    };
}
test('processor failure destroys kernel and preserves original error',()=>{
    for(const throwOnStop of [false,true]){
        const messages=[],mixer=new LuauAudioMixer(m=>messages.push(m),new Int32Array(new SharedArrayBuffer(16))),vm=kernel(throwOnStop);
        mixer.lanes.set(1,{exports:vm.exports,store:vm.store});mixer.relist();
        mixer.fail(1,'original budget failure');
        assert.equal(vm.stops,1);assert.equal(vm.disposals,1);assert.equal(mixer.lanes.size,0);
        assert.deepEqual(messages,[{id:1,kind:'failed',text:'original budget failure'}]);
    }
});
test('a trapping stop is not retried and emits only the failure',()=>{
    const messages=[],mixer=new LuauAudioMixer(m=>messages.push(m),new Int32Array(new SharedArrayBuffer(16))),vm=kernel(true);
    mixer.lanes.set(1,{exports:vm.exports,store:vm.store});mixer.relist();mixer.stop(1);
    assert.equal(vm.stops,1);assert.equal(vm.disposals,1);assert.equal(mixer.lanes.size,0);
    assert.deepEqual(messages,[{id:1,kind:'failed',text:'destructor trapped'}]);
});
test('stageModules chunks large registries within per-request bounds',()=>{
    const memory=new WebAssembly.Memory({initial:1});
    const requests=[];let length=0;
    const exports={
        memory,
        nuxie_audio_alloc:len=>{assert.ok(len<512,`single request stayed bounded: ${len}`);return 128;},
        nuxie_audio_free:()=>{},
        nuxie_audio_request(ptr,size){
            requests.push(JSON.parse(new TextDecoder().decode(new Uint8Array(memory.buffer,ptr,size))));
            const bytes=new TextEncoder().encode('{"ok":true,"value":null}');length=bytes.length;
            new Uint8Array(memory.buffer,1024,length).set(bytes);return 1024;
        },
        nuxie_audio_response_len:()=>length,
    };
    stageModules(exports,{alpha:[1,2,3,4,5],empty:[],beta:[9,8]},2);
    assert.deepEqual(requests,[
        {op:'stage_module',name:'alpha',bytes:[1,2],reset:true},
        {op:'stage_module',name:'alpha',bytes:[3,4],reset:false},
        {op:'stage_module',name:'alpha',bytes:[5],reset:false},
        {op:'stage_module',name:'empty',bytes:[],reset:true},
        {op:'stage_module',name:'beta',bytes:[9,8],reset:true},
    ]);
});
test('stageModules rejects oversized registries before allocating on the audio thread',()=>{
    let allocCalls=0;
    const exports={
        memory:new WebAssembly.Memory({initial:1}),
        nuxie_audio_alloc:()=>{allocCalls++;return 128;},
        nuxie_audio_free:()=>{},
        nuxie_audio_request:()=>{throw Error('should not be reached');},
        nuxie_audio_response_len:()=>0,
    };
    // Names (2 B) + payloads (6 B) = 8 B, but 4 chunks add 4 * STAGED_CHUNK_SLOT_BYTES,
    // exceeding a 20-byte budget before the first wasm allocation.
    const rawLimit=2+6+4*STAGED_CHUNK_SLOT_BYTES-1;
    assert.throws(
        ()=>stageModules(exports,{a:[1,2,3],b:[4,5,6]},2,rawLimit),
        /64 MiB limit/,
    );
    assert.throws(
        ()=>stageModules(exports,{a:[1],b:[2],c:[3]},2,1024,2),
        /too many staged processor modules/,
    );
    assert.equal(allocCalls,0);
});
