use rust_synth_engine::{song::Song,live_engine::LoopMonitor};
fn main(){
for name in ["hey_jude","dammit","fur_elise"]{
 let song=Song::read(&Song::default_path(name)).unwrap();
 for id in 1..=9{
 let c=figurine::character::Character::from_wire(id).unwrap();
 let mut engine=song.prepare_for_player(None,44100,LoopMonitor::default(),c.instruments()).unwrap();
 engine.start_at_beat(0.);
 let mut hash=0u64;
 for _ in 0..44100*6{let sample=engine.next_frame(&mut [0.;2]);hash=hash.wrapping_mul(113)^u64::from(sample.to_bits());}
 println!("{name} {id} {c} {hash}");
 }
}
}
