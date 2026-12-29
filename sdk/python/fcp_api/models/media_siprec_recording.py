from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="MediaSiprecRecording")



@_attrs_define
class MediaSiprecRecording:
    """ A recording's SIPREC session.

        Attributes:
            status (str): `recording`, or `failed` when the server did not take the call and
                the file goes on alone.
            server (None | str | Unset): The server, while it records.
            sip_call_id (None | str | Unset): The recording session's SIP Call-ID.
            reason (None | str | Unset): Why the server did not take the call.
     """

    status: str
    server: None | str | Unset = UNSET
    sip_call_id: None | str | Unset = UNSET
    reason: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        status = self.status

        server: None | str | Unset
        if isinstance(self.server, Unset):
            server = UNSET
        else:
            server = self.server

        sip_call_id: None | str | Unset
        if isinstance(self.sip_call_id, Unset):
            sip_call_id = UNSET
        else:
            sip_call_id = self.sip_call_id

        reason: None | str | Unset
        if isinstance(self.reason, Unset):
            reason = UNSET
        else:
            reason = self.reason


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "status": status,
        })
        if server is not UNSET:
            field_dict["server"] = server
        if sip_call_id is not UNSET:
            field_dict["sip_call_id"] = sip_call_id
        if reason is not UNSET:
            field_dict["reason"] = reason

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        status = d.pop("status")

        def _parse_server(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        server = _parse_server(d.pop("server", UNSET))


        def _parse_sip_call_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        sip_call_id = _parse_sip_call_id(d.pop("sip_call_id", UNSET))


        def _parse_reason(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        reason = _parse_reason(d.pop("reason", UNSET))


        media_siprec_recording = cls(
            status=status,
            server=server,
            sip_call_id=sip_call_id,
            reason=reason,
        )


        media_siprec_recording.additional_properties = d
        return media_siprec_recording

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
