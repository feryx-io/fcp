from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast
import datetime






T = TypeVar("T", bound="PageSiprecSessionResponseDataItem")



@_attrs_define
class PageSiprecSessionResponseDataItem:
    """ One SIPREC session of a call's recording, or one server's refusal.

        Attributes:
            id (str):
            tenant_id (str):
            call_id (str):
            server_name (str):
            server_uri (str):
            outcome (str): `recording`, `ended` (by the node), `server_ended` (its BYE) or
                `failed` (the server did not take the call).
            started_at (datetime.datetime):
            packets (int): Packets forked to the server, both streams, counted at the end.
            recording_id (None | str | Unset): The file recorded beside it, when there is one.
            node_id (None | str | Unset):
            sip_call_id (None | str | Unset): The recording dialog's Call-ID.
            session_id (None | str | Unset): The RFC 7865 session id the metadata gave the server.
            reason (None | str | Unset):
            ended_at (datetime.datetime | None | Unset):
            site_id (None | str | Unset): The site the call was recorded at, for a session its link shipped.
     """

    id: str
    tenant_id: str
    call_id: str
    server_name: str
    server_uri: str
    outcome: str
    started_at: datetime.datetime
    packets: int
    recording_id: None | str | Unset = UNSET
    node_id: None | str | Unset = UNSET
    sip_call_id: None | str | Unset = UNSET
    session_id: None | str | Unset = UNSET
    reason: None | str | Unset = UNSET
    ended_at: datetime.datetime | None | Unset = UNSET
    site_id: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        tenant_id = self.tenant_id

        call_id = self.call_id

        server_name = self.server_name

        server_uri = self.server_uri

        outcome = self.outcome

        started_at = self.started_at.isoformat()

        packets = self.packets

        recording_id: None | str | Unset
        if isinstance(self.recording_id, Unset):
            recording_id = UNSET
        else:
            recording_id = self.recording_id

        node_id: None | str | Unset
        if isinstance(self.node_id, Unset):
            node_id = UNSET
        else:
            node_id = self.node_id

        sip_call_id: None | str | Unset
        if isinstance(self.sip_call_id, Unset):
            sip_call_id = UNSET
        else:
            sip_call_id = self.sip_call_id

        session_id: None | str | Unset
        if isinstance(self.session_id, Unset):
            session_id = UNSET
        else:
            session_id = self.session_id

        reason: None | str | Unset
        if isinstance(self.reason, Unset):
            reason = UNSET
        else:
            reason = self.reason

        ended_at: None | str | Unset
        if isinstance(self.ended_at, Unset):
            ended_at = UNSET
        elif isinstance(self.ended_at, datetime.datetime):
            ended_at = self.ended_at.isoformat()
        else:
            ended_at = self.ended_at

        site_id: None | str | Unset
        if isinstance(self.site_id, Unset):
            site_id = UNSET
        else:
            site_id = self.site_id


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "tenant_id": tenant_id,
            "call_id": call_id,
            "server_name": server_name,
            "server_uri": server_uri,
            "outcome": outcome,
            "started_at": started_at,
            "packets": packets,
        })
        if recording_id is not UNSET:
            field_dict["recording_id"] = recording_id
        if node_id is not UNSET:
            field_dict["node_id"] = node_id
        if sip_call_id is not UNSET:
            field_dict["sip_call_id"] = sip_call_id
        if session_id is not UNSET:
            field_dict["session_id"] = session_id
        if reason is not UNSET:
            field_dict["reason"] = reason
        if ended_at is not UNSET:
            field_dict["ended_at"] = ended_at
        if site_id is not UNSET:
            field_dict["site_id"] = site_id

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        id = d.pop("id")

        tenant_id = d.pop("tenant_id")

        call_id = d.pop("call_id")

        server_name = d.pop("server_name")

        server_uri = d.pop("server_uri")

        outcome = d.pop("outcome")

        started_at = datetime.datetime.fromisoformat(d.pop("started_at"))




        packets = d.pop("packets")

        def _parse_recording_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        recording_id = _parse_recording_id(d.pop("recording_id", UNSET))


        def _parse_node_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        node_id = _parse_node_id(d.pop("node_id", UNSET))


        def _parse_sip_call_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        sip_call_id = _parse_sip_call_id(d.pop("sip_call_id", UNSET))


        def _parse_session_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        session_id = _parse_session_id(d.pop("session_id", UNSET))


        def _parse_reason(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        reason = _parse_reason(d.pop("reason", UNSET))


        def _parse_ended_at(data: object) -> datetime.datetime | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, str):
                    raise TypeError()
                ended_at_type_0 = datetime.datetime.fromisoformat(data)



                return ended_at_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(datetime.datetime | None | Unset, data)

        ended_at = _parse_ended_at(d.pop("ended_at", UNSET))


        def _parse_site_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        site_id = _parse_site_id(d.pop("site_id", UNSET))


        page_siprec_session_response_data_item = cls(
            id=id,
            tenant_id=tenant_id,
            call_id=call_id,
            server_name=server_name,
            server_uri=server_uri,
            outcome=outcome,
            started_at=started_at,
            packets=packets,
            recording_id=recording_id,
            node_id=node_id,
            sip_call_id=sip_call_id,
            session_id=session_id,
            reason=reason,
            ended_at=ended_at,
            site_id=site_id,
        )


        page_siprec_session_response_data_item.additional_properties = d
        return page_siprec_session_response_data_item

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
