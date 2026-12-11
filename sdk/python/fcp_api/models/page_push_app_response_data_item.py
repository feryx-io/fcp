from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.push_provider import PushProvider
from ..types import UNSET, Unset
from typing import cast
import datetime






T = TypeVar("T", bound="PagePushAppResponseDataItem")



@_attrs_define
class PagePushAppResponseDataItem:
    """ A push app as the API shows it: never its secret, only whether it has
    one.

        Attributes:
            id (str):
            provider (PushProvider): `apns`, `fcm` or `relay`.
            has_secret (bool): Whether its key, service account or token is set.
            created_at (datetime.datetime):
            updated_at (datetime.datetime):
            team_id (None | str | Unset): APNs: the Apple team.
            key_id (None | str | Unset): APNs: the key's id.
            topics (list[str] | None | Unset): APNs: the topics the key pushes to (the bundle id with `.voip`).
            sandbox (bool | None | Unset): APNs: Apple's development service.
            project_id (None | str | Unset): FCM: the Firebase project.
            url (None | str | Unset): Relay: the site link's `/push`.
            endpoint (None | str | Unset): Another service to send to (a stand-in, for tests).
     """

    id: str
    provider: PushProvider
    has_secret: bool
    created_at: datetime.datetime
    updated_at: datetime.datetime
    team_id: None | str | Unset = UNSET
    key_id: None | str | Unset = UNSET
    topics: list[str] | None | Unset = UNSET
    sandbox: bool | None | Unset = UNSET
    project_id: None | str | Unset = UNSET
    url: None | str | Unset = UNSET
    endpoint: None | str | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        provider = self.provider.value

        has_secret = self.has_secret

        created_at = self.created_at.isoformat()

        updated_at = self.updated_at.isoformat()

        team_id: None | str | Unset
        if isinstance(self.team_id, Unset):
            team_id = UNSET
        else:
            team_id = self.team_id

        key_id: None | str | Unset
        if isinstance(self.key_id, Unset):
            key_id = UNSET
        else:
            key_id = self.key_id

        topics: list[str] | None | Unset
        if isinstance(self.topics, Unset):
            topics = UNSET
        elif isinstance(self.topics, list):
            topics = self.topics


        else:
            topics = self.topics

        sandbox: bool | None | Unset
        if isinstance(self.sandbox, Unset):
            sandbox = UNSET
        else:
            sandbox = self.sandbox

        project_id: None | str | Unset
        if isinstance(self.project_id, Unset):
            project_id = UNSET
        else:
            project_id = self.project_id

        url: None | str | Unset
        if isinstance(self.url, Unset):
            url = UNSET
        else:
            url = self.url

        endpoint: None | str | Unset
        if isinstance(self.endpoint, Unset):
            endpoint = UNSET
        else:
            endpoint = self.endpoint


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "provider": provider,
            "has_secret": has_secret,
            "created_at": created_at,
            "updated_at": updated_at,
        })
        if team_id is not UNSET:
            field_dict["team_id"] = team_id
        if key_id is not UNSET:
            field_dict["key_id"] = key_id
        if topics is not UNSET:
            field_dict["topics"] = topics
        if sandbox is not UNSET:
            field_dict["sandbox"] = sandbox
        if project_id is not UNSET:
            field_dict["project_id"] = project_id
        if url is not UNSET:
            field_dict["url"] = url
        if endpoint is not UNSET:
            field_dict["endpoint"] = endpoint

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        id = d.pop("id")

        provider = PushProvider(d.pop("provider"))




        has_secret = d.pop("has_secret")

        created_at = datetime.datetime.fromisoformat(d.pop("created_at"))




        updated_at = datetime.datetime.fromisoformat(d.pop("updated_at"))




        def _parse_team_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        team_id = _parse_team_id(d.pop("team_id", UNSET))


        def _parse_key_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        key_id = _parse_key_id(d.pop("key_id", UNSET))


        def _parse_topics(data: object) -> list[str] | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, list):
                    raise TypeError()
                topics_type_0 = cast(list[str], data)

                return topics_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(list[str] | None | Unset, data)

        topics = _parse_topics(d.pop("topics", UNSET))


        def _parse_sandbox(data: object) -> bool | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(bool | None | Unset, data)

        sandbox = _parse_sandbox(d.pop("sandbox", UNSET))


        def _parse_project_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        project_id = _parse_project_id(d.pop("project_id", UNSET))


        def _parse_url(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        url = _parse_url(d.pop("url", UNSET))


        def _parse_endpoint(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        endpoint = _parse_endpoint(d.pop("endpoint", UNSET))


        page_push_app_response_data_item = cls(
            id=id,
            provider=provider,
            has_secret=has_secret,
            created_at=created_at,
            updated_at=updated_at,
            team_id=team_id,
            key_id=key_id,
            topics=topics,
            sandbox=sandbox,
            project_id=project_id,
            url=url,
            endpoint=endpoint,
        )


        page_push_app_response_data_item.additional_properties = d
        return page_push_app_response_data_item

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
